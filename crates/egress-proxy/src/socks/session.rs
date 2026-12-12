use super::{
    resources::{Budget, UdpResources},
    routing,
};
use crate::{
    counting::Counted,
    sink::{EgressSink, ProxyEvent, ProxyKind},
};
use anyhow::Result;
use firemage_egress_policy::{Decision, EgressPolicy, SocksTransport};
use firemage_request_signing::SecretResolver;
use firemage_socks_protocol::{Address, Command, Reply, read_greeting, read_request, write_reply};
use firemage_wire::Verdict;
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, net::TcpStream};
use tokio_util::sync::CancellationToken;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn serve(
    mut stream: TcpStream,
    vm: &str,
    policy: &EgressPolicy,
    secrets: Arc<dyn SecretResolver>,
    cancel: &CancellationToken,
    sink: Arc<dyn EgressSink>,
    budget: &Budget,
    resources: Arc<UdpResources>,
) {
    let Ok(_permit) = budget.connections.clone().try_acquire_owned() else {
        return;
    };
    let started = std::time::Instant::now();
    let mut event = ProxyEvent::new(
        vm,
        ProxyKind::Socks {
            transport: SocksTransport::Tcp,
        },
        Verdict::Denied,
    );
    let result:Result<()>=async {
        let handshake=tokio::time::timeout(Duration::from_secs(10),async {
            let methods=read_greeting(&mut stream).await?;
            if !methods.contains(&0){stream.write_all(&[5,255]).await?;anyhow::bail!("SOCKS authentication method unavailable");}
            stream.write_all(&[5,0]).await?;
            read_request(&mut stream).await
        });
        let request=tokio::select!{_=cancel.cancelled()=>return Ok(()),request=handshake=>request??};
        if request.command==Command::UdpAssociate {event.kind=ProxyKind::Socks{transport:SocksTransport::Udp};}
        let listener=policy.socks_listener.as_ref().ok_or_else(||anyhow::anyhow!("SOCKS listener unavailable"))?;
        if request.command==Command::UdpAssociate && policy.is_socks_transport_enabled(SocksTransport::Udp) {
            event.verdict=Verdict::Allowed;
            let mut acknowledged=false;
            let result=super::association::serve(&mut stream,request.address,vm,policy,secrets.clone(),cancel,resources,budget,sink.clone(),&mut acknowledged).await;
            if result.is_err() && !acknowledged{let _=reply(&mut stream,1).await;}
            return result;
        }
        if request.command!=Command::Connect || !policy.is_socks_transport_enabled(SocksTransport::Tcp) {reply(&mut stream,7).await?;anyhow::bail!("SOCKS command unavailable");}
        let index=match routing::decision(policy,SocksTransport::Tcp,&request.address){
            Decision::Allow(index)=>index,
            Decision::Deny(index)=>{
                event=super::events::outcome(vm,policy,SocksTransport::Tcp,&request.address,index,Verdict::Denied,Some("SOCKS destination denied"));
                reply(&mut stream,2).await?;anyhow::bail!("SOCKS destination denied");
            }
        };
        event=super::events::outcome(vm,policy,SocksTransport::Tcp,&request.address,Some(index),Verdict::Allowed,None);
        let rule=&policy.socks[index];
        let upstream=rule.upstream.as_ref().ok_or_else(||anyhow::anyhow!("unresolved SOCKS route"))?.resolved_proxy()?;
        // One client span per allowed CONNECT, from dial to close.
        let unit=firemage_trace_context::Unit::new(firemage_trace_context::Operation::EgressRequest).with_vm(vm);
        let mut totals=(0,0);
        let relayed:Result<()>=unit.run_result(async {
        let connecting=async {
            let target=routing::target(policy,index,&request.address).await?;
            crate::transport::connect(&target,upstream,secrets.as_ref()).await
        };
        let connected=tokio::select!{_=cancel.cancelled()=>return Ok(()),result=connecting=>result};
        let upstream_stream=match connected{Ok(stream)=>stream,Err(_)=>{reply(&mut stream,4).await?;anyhow::bail!("SOCKS destination unavailable");}};
        reply(&mut stream,0).await?;
        let (stream,counted)=Counted::new(stream);
        let result=tokio::select!{_=cancel.cancelled()=>Ok(()),result=super::relay::relay(stream,upstream_stream,&listener.limits)=>result};
        totals=(counted.read.load(Ordering::Relaxed),counted.written.load(Ordering::Relaxed));
        result
        }).await;
        (event.bytes_out,event.bytes_in)=totals;
        relayed
    }.await;
    if result.is_err() {
        event
            .reason
            .get_or_insert_with(|| "SOCKS session ended or destination unavailable".into());
        if event.verdict == Verdict::Allowed {
            event.verdict = Verdict::Failed;
        }
    }
    event.duration_ms = started.elapsed().as_millis() as u64;
    sink.emit(event);
}

async fn reply(stream: &mut TcpStream, code: u8) -> Result<()> {
    write_reply(
        stream,
        &Reply {
            code,
            bound: Address::Ip(stream.local_addr()?),
        },
    )
    .await
}
