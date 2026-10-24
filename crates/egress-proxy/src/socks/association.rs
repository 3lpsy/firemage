use super::{
    flow::{Flow, Packet, Response},
    resources::{Budget, UdpResources},
    routing,
};
use anyhow::{Result, ensure};
use firemage_egress_policy::{Decision, EgressPolicy, SocksTransport};
use firemage_request_signing::SecretResolver;
use firemage_socks_protocol::{
    Address, MAX_DATAGRAM_BYTES, Reply, decode_datagram, encode_datagram, write_reply,
};
use firemage_wire::Verdict;
use std::{collections::HashMap, sync::Arc};
use tokio::{
    net::TcpStream,
    sync::{Semaphore, mpsc},
    task::JoinSet,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

struct Child {
    id: u64,
    sender: mpsc::Sender<Packet>,
}

/// Cleanup runs after cancellation and TCP loss; its grant is revoked before the relay port retires.
#[allow(clippy::too_many_arguments)]
pub(super) async fn serve(
    stream: &mut TcpStream,
    requested: Address,
    vm: &str,
    policy: &EgressPolicy,
    secrets: Arc<dyn SecretResolver>,
    cancel: &CancellationToken,
    resources: Arc<UdpResources>,
    budget: &Budget,
    sink: Arc<dyn crate::EgressSink>,
    acknowledged: &mut bool,
) -> Result<()> {
    let _permit = budget.associations.clone().try_acquire_owned()?;
    let limits = &policy
        .socks_listener
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("SOCKS listener unavailable"))?
        .limits;
    let guest = stream.peer_addr()?.ip();
    let gateway = stream.local_addr()?.ip();
    let mut client = match requested {
        Address::Ip(address) => {
            ensure!(
                address.ip().is_unspecified()
                    || address.ip().to_canonical() == guest.to_canonical(),
                "SOCKS UDP client address differs from control peer"
            );
            (address.port() != 0).then_some(std::net::SocketAddr::new(guest, address.port()))
        }
        Address::Domain { .. } => anyhow::bail!("SOCKS UDP client must be a proved guest address"),
    };
    let lease = resources.gateways.allocate(gateway)?;
    let socket = lease.socket();
    let grants = resources
        .grants
        .get()
        .ok_or_else(|| anyhow::anyhow!("SOCKS UDP network adapter unavailable"))?;
    let key = uuid::Uuid::new_v4().to_string();
    let child_cancel = cancel.child_token();
    let mut tasks = JoinSet::new();
    let mut children: HashMap<Address, Child> = HashMap::new();
    let queue = Arc::new(Semaphore::new(limits.queued_datagrams.into()));
    let (returns, mut returned) = mpsc::channel::<Response>(limits.queued_datagrams.into());
    let mut counter = 0u64;
    let mut remaining = limits.bytes_per_connection;
    let failures = Arc::new(super::events::Failures::default());
    let result=async {
        grants.set(vm,&key,socket.clone(),client.map_or(0,|peer|peer.port())).await?;
        ensure!(!cancel.is_cancelled(),"SOCKS UDP registration revoked");
        write_reply(stream,&Reply{code:0,bound:Address::Ip(socket.local_addr()?)}).await?;
        *acknowledged=true;
        let mut packet=vec![0;MAX_DATAGRAM_BYTES+1];
        let mut activity=Instant::now();
        let idle=Duration::from_secs(u64::from(limits.idle_secs));
        let mut refresh=tokio::time::interval(Duration::from_secs(10));
        refresh.tick().await;
        loop {
            tokio::select! {
                biased;
                _=cancel.cancelled()=>return Ok(()),
                result=async {stream.peek(&mut [0;1]).await}=>{ensure!(result?==0,"unexpected UDP control data");return Ok(());},
                _=tokio::time::sleep_until(activity+idle)=>anyhow::bail!("SOCKS UDP idle limit reached"),
                _=refresh.tick()=>{grants.set(vm,&key,socket.clone(),client.map_or(0,|peer|peer.port())).await?;},
                joined=tasks.join_next(),if !tasks.is_empty()=>{
                    if let Some(Ok(id))=joined {children.retain(|_,child|child.id!=id);}
                },
                response=returned.recv()=>{
                    let Some(response)=response else{return Ok(());};
                    if let Some(sent)=forward_response(response,&children,client,&mut remaining,&socket).await? {
                        activity=sent;
                    }
                },
                incoming=socket.recv_from(&mut packet)=>{
                    let (length,source)=incoming?;
                    if source.ip()!=guest || client.is_some_and(|peer|peer!=source){continue;}
                    let Ok((address,payload))=decode_datagram(&packet[..length]) else{continue;};
                    let index=match routing::decision(policy,SocksTransport::Udp,&address) {
                        Decision::Allow(index)=>index,
                        Decision::Deny(index)=>{failures.emit(sink.as_ref(),super::events::outcome(vm,policy,SocksTransport::Udp,&address,index,Verdict::Denied,Some("SOCKS destination denied")));continue;},
                    };
                    if client.is_none(){
                        grants.set(vm,&key,socket.clone(),source.port()).await?;
                        ensure!(!cancel.is_cancelled(),"SOCKS UDP registration revoked");
                        client=Some(source);
                    }
                    let Ok(queued)=Packet::new(payload,&resources.packets,&queue) else{continue;};
                    if !children.contains_key(&address){
                        if children.len()>=usize::from(limits.flows_per_association){continue;}
                        let opening=Flow::open(policy,index,&address,&resources,secrets.as_ref());
                        let flow=tokio::select! {
                            biased;
                            _=cancel.cancelled()=>return Ok(()),
                            _=async {stream.peek(&mut [0;1]).await}=>return Ok(()),
                            flow=opening=>match flow{Ok(flow)=>flow,Err(_)=>{failures.emit(sink.as_ref(),super::events::outcome(vm,policy,SocksTransport::Udp,&address,Some(index),Verdict::Failed,Some("SOCKS UDP destination unavailable")));continue;}},
                        };
                        counter=counter.checked_add(1).ok_or_else(||anyhow::anyhow!("SOCKS flow generation exhausted"))?;
                        let id=counter;
                        let (sender,receiver)=mpsc::channel(limits.queued_datagrams.into());
                        let (returns,resources,queue,cancel)=(returns.clone(),resources.clone(),queue.clone(),child_cancel.clone());
                        let mut outcome=super::events::outcome(vm,policy,SocksTransport::Udp,&address,Some(index),Verdict::Allowed,None);
                        sink.emit(outcome.clone());
                        let (sink,failures)=(sink.clone(),failures.clone());
                        let started=Instant::now();
                        tasks.spawn(async move{
                            if flow.run(id,receiver,returns,resources,queue,cancel).await.is_err(){
                                outcome.at_ms=crate::sink::now_ms();
                                outcome.duration_ms=started.elapsed().as_millis() as u64;
                                outcome.verdict=Verdict::Failed;
                                outcome.reason=Some("SOCKS UDP flow ended or destination unavailable".into());
                                failures.emit(sink.as_ref(),outcome);
                            }
                            id
                        });
                        children.insert(address.clone(),Child{id,sender});
                    }
                    if let Some(child)=children.get(&address) {
                        let next=remaining.checked_sub(payload.len() as u64).ok_or_else(||anyhow::anyhow!("SOCKS UDP byte limit reached"))?;
                        if child.sender.try_send(queued).is_ok(){
                            remaining=next;
                            activity=Instant::now();
                        }
                    }
                }
            }
        }
    }.await;
    child_cancel.cancel();
    tasks.shutdown().await;
    let revoked = grants.revoke(vm, &key).await;
    drop(socket);
    drop(lease);
    revoked?;
    result
}

/// Queued replies lose authority when their child generation exits or is replaced.
async fn forward_response(
    response: Response,
    children: &HashMap<Address, Child>,
    client: Option<std::net::SocketAddr>,
    remaining: &mut u64,
    socket: &tokio::net::UdpSocket,
) -> Result<Option<Instant>> {
    if !children.values().any(|child| child.id == response.flow) {
        return Ok(None);
    }
    let Some(peer) = client else {
        return Ok(None);
    };
    *remaining = remaining
        .checked_sub(response.packet.bytes.len() as u64)
        .ok_or_else(|| anyhow::anyhow!("SOCKS UDP byte limit reached"))?;
    let packet = encode_datagram(&response.destination, &response.packet.bytes)?;
    socket.send_to(&packet, peer).await?;
    Ok(Some(Instant::now()))
}

#[cfg(test)]
#[path = "tests/response_tests.rs"]
mod response_tests;
