const original=window.fetch.bind(window), vm=arguments[0], rawVm=arguments[1];
const id=n=>`00000000-0000-4000-8000-${String(n).padStart(12,'0')}`;
const phone={id:id(1),revision:1,identity:{kind:'usbmuxd',udid:'00008110-0012345678901234'},name:'usbmuxd device',lifetime:'durable'};
const sensor={id:id(2),revision:1,identity:{kind:'bluetooth',adapter:'AA:BB:CC:DD:EE:01',address:'AA:BB:CC:DD:EE:02',address_type:'random'},name:'GATT sensor',lifetime:'temporary'};
const state=window.__hardwareFetch={requests:[],devices:[],observations:[phone],scan:null,conflict:false,rawVm,raw:{vm_id:rawVm.id,revision:0,desired:{grants:[],recording:false},endpoints:{usbmuxd:null,bluetooth:null},devices:[],active_connections:0,bytes_up:0,bytes_down:0,pending:false,error:null,raw_usb:{method:'raw-usb',state:'unavailable',reason:'The current guest kernel has no VHCI controller. Select a compatible kernel; this requires a VM restart.'}},status:{vm_id:vm.id,revision:0,desired:{grants:[],recording:false},endpoints:{usbmuxd:null,bluetooth:null},devices:[],active_connections:0,bytes_up:0,bytes_down:0,pending:false,error:null}};
const response=(value,status=200)=>new Response(JSON.stringify(value),{status,headers:{'Content-Type':'application/json'}});
const refresh=()=>{
 for(const device of state.devices)device.attachments=[state.status,state.raw].flatMap(s=>s.desired.grants.filter(g=>g.device===device.id).map(g=>({vm_id:s.vm_id,vm_name:s.vm_id===vm.id?vm.spec.name:rawVm.spec.name,access:g.access})));
 for(const s of [state.status,state.raw])s.devices=state.devices.filter(d=>d.attachments.some(a=>a.vm_id===s.vm_id));
 return state.status;
};
window.fetch=async(input,options={})=>{
 const url=new URL(typeof input==='string'?input:input.url,location.origin);
 const method=options.method??input.method??'GET';
 if(url.pathname==='/v1/vms'&&method==='GET'){const result=await original(input,options);const rows=await result.json();return response(rows.map(row=>row.id===rawVm.id?state.rawVm:row));}
 if(url.pathname===`/v1/vms/${rawVm.id}`&&method==='GET')return response(state.rawVm);
 if(!url.pathname.startsWith('/v1/hardware')&&![''+vm.id,rawVm.id].some(id=>url.pathname===`/v1/vms/${id}/hardware`))return original(input,options);
 const raw=options.body??(typeof input!=='string'&&method!=='GET'?await input.clone().text():null),body=raw?JSON.parse(raw):null;
 state.requests.push({path:url.pathname,search:url.search,method,body});
 if(url.pathname.endsWith('/events')){
  const events=[];
  if(state.status.desired.recording)events.push({id:id(9),vm_id:vm.id,run_id:null,device_id:state.status.desired.grants[0]?.device??null,generation:1,method:'usbmuxd',operation:'connect',port:62078,verdict:'allowed',started_at_ms:1800000000000,duration_ms:350,bytes_up:4096,bytes_down:8192});
  if(state.raw.desired.recording)events.push({id:id(10),vm_id:rawVm.id,run_id:null,device_id:state.raw.desired.grants[0]?.device??null,generation:1,method:'raw-usb',operation:'transfer',port:null,verdict:'failed',started_at_ms:1800000001000,duration_ms:1000,bytes_up:16384,bytes_down:16384,raw_usb:{submitted:12,completed:11,errors:1,stream_errors:0}});
  return response({events:events.filter(e=>['vm','run','device'].every(key=>!url.searchParams.has(key)||e[`${key}_id`]===url.searchParams.get(key))),next_cursor:null});
 }
 if([vm.id,rawVm.id].some(id=>url.pathname===`/v1/vms/${id}/hardware`)){
  const current=url.pathname.includes(rawVm.id)?state.raw:state.status;
  if(method==='PUT'){
   if(state.conflict){state.conflict=false;current.revision++;current.desired.recording=true;}
   if(body.revision!==current.revision)return response({error:'Hardware changed. Refresh current access before saving.'},409);
   current.desired=body.desired;current.revision++;
   for(const grant of body.desired.grants){const device=state.devices.find(d=>d.id===grant.device);if(device.identity.kind==='usbmuxd')current.endpoints.usbmuxd??=32001;if(device.identity.kind==='bluetooth')current.endpoints.bluetooth??=32002;}
  }
  refresh();return response(current);
 }
 if(url.pathname==='/v1/hardware'){refresh();return response({capabilities:[{method:'raw-usb',state:'present',reason:null},{method:'usbmuxd',state:'present',reason:null},{method:'bluetooth',state:'present',reason:null}],devices:state.devices,observations:state.observations.filter(o=>!state.devices.some(d=>JSON.stringify(d.identity)===JSON.stringify(o.identity)))});}
 if(url.pathname.startsWith('/v1/hardware/discovery')){
  if(method==='POST'){state.scan={id:id(3),expires_at_ms:Date.now()+30000,observations:[sensor]};state.observations.push(sensor);}
  if(method==='DELETE'){state.scan=null;return response({});}
  return response(state.scan);
 }
 const device=state.devices.find(d=>d.id===url.pathname.split('/')[4]);
 if(method==='POST'){
  const observation=state.observations.find(o=>o.id===body.observation);
  if(!observation||observation.revision!==body.revision)return response({error:'Observation expired'},409);
  const enrolled={...observation,id:crypto.randomUUID(),alias:body.alias,state:'present',attachments:[],active_connections:0,bytes_up:0,bytes_down:0,error:null};delete enrolled.name;
  state.devices.push(enrolled);return response(enrolled,201);
 }
 if(method==='PUT'&&device){device.alias=body.alias;device.revision++;return response(device);}
 if(method==='DELETE'&&device){state.devices=state.devices.filter(d=>d.id!==device.id);return response({});}
 return response({error:'Unknown hardware fixture request'},404);
};
return true;
