const original=window.fetch.bind(window);
const vm=arguments[0];
const state=window.__servicesFetch={original,maps:[],requests:[],closed:false,vm};
const response=(value,status=200)=>new Response(JSON.stringify(value),{status,headers:{'Content-Type':'application/json'}});
const update=(row)=>{row.status={state:row.definition.enabled?'waiting':'disabled',routes:row.definition.routes.map(route=>({route_id:route.id,vm_id:row.attachments.find(a=>a.route_id===route.id)?.vm_id??null,run_id:null,generation:null,state:'waiting'})),certificates:row.definition.listener.tls?row.definition.listener.tls.identities.map(identity=>({hostnames:identity.hostnames,expires_at_ms:1893456000000})):[],error:null};return row;};
window.fetch=async(input,options={})=>{
 const url=new URL(typeof input==='string'?input:input.url,location.origin);
 const method=options.method??input.method??'GET';
 const rawBody=options.body??(typeof input!=='string'&&input.clone&&method!=='GET'?await input.clone().text():null);
 const body=rawBody?JSON.parse(rawBody):null;
 if(url.pathname.startsWith('/v1/service-maps')||url.pathname.includes('/services/events')){
  state.requests.push({path:url.pathname,search:url.search,method,body});
  const id=url.pathname.split('/')[3];const row=state.maps.find(row=>row.id===id);
  if(url.pathname.endsWith('/events')){
   const source=row??state.maps[0];if(!source)return response({events:[],next_cursor:null});
   const event={id:1,service_map_id:source.id,route_id:source.definition.routes[0].id,vm_id:vm.id,run_id:null,connection_id:'00000000-0000-4000-8000-000000000001',generation:1,protocol:'websocket',state:state.closed?'closed':'open',started_at_ms:1800000000000,updated_at_ms:1800000010000,bytes_in:4096,bytes_out:8192,client_address:'127.0.0.1:50123',hostname:'app.example.com',method:'GET',path:'/socket',status:101,termination:state.closed?'peer-eof':null};
   return response({events:(!url.searchParams.get('protocol')||url.searchParams.get('protocol')==='websocket')?[event]:[],next_cursor:null});
  }
  if(method==='POST') {const created=update({id:crypto.randomUUID(),owner_id:vm.owner_id,revision:1,definition:body.definition,attachments:body.bindings??[]});state.maps.push(created);return response(created,201);}
  if(method==='PUT'&&row){if(body.revision!==row.revision)return response({error:'Revision conflict'},409);row.definition=body.definition;row.attachments=body.bindings??row.attachments;row.revision++;return response(update(row));}
  if(method==='DELETE'&&row){if(Number(url.searchParams.get('revision'))!==row.revision)return response({error:'Revision conflict'},409);state.maps=state.maps.filter(map=>map.id!==id);return response({});}
  return response(row??state.maps);
 }
 if(url.pathname==='/v1/vms'&&method==='GET')return response([state.vm]);
 if(url.pathname===`/v1/vms/${vm.id}`){state.requests.push({path:url.pathname,method});if(method==='PUT')state.vm={...state.vm,spec:body};return response(state.vm);}
 return original(input,options);
};
return true;
