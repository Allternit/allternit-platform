(() => {
  'use strict';
  const $ = id => document.getElementById(id);
  const esc = value => String(value ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
  const money = cents => new Intl.NumberFormat('en-US',{style:'currency',currency:'USD',maximumFractionDigits:2,minimumFractionDigits:0}).format(cents/100);
  const miles = meters => Math.round(meters/1609.344).toLocaleString();
  const hours = seconds => (seconds/3600).toFixed(1)+' h';
  let workspace = null, selected = null, token = '', bridge = false, busy = false, offline = false, phoneDat = false, phoneCapture = null;
  const phoneBrowser = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform==='MacIntel' && navigator.maxTouchPoints>1);
  let driver = !!window.FREIGHT_DRIVER, step = 0, sceneDispose = () => {}, dialogResolve = null;
  let lastSearch = null, rpcId = 0, twinGeneration = 0;
  const requests = new Map();
  function notice(text, error=false) { $('notice').textContent=text; $('notice').classList.toggle('error',error); }
  function context(ctx) {
    if(ctx?.theme) document.documentElement.style.colorScheme=ctx.theme;
    for(const [key,value] of Object.entries(ctx?.styles?.variables || {})) if(key.startsWith('--') && typeof value==='string') document.documentElement.style.setProperty(key,value);
  }
  function rpc(method, params={}) {
    const id=++rpcId;
    return new Promise((resolve,reject)=>{
      const timer=setTimeout(()=>{requests.delete(id);reject(new Error('The host did not respond. Refresh before retrying a write.'));},45000);
      requests.set(id,{resolve,reject,timer});
      window.parent.postMessage({jsonrpc:'2.0',id,method,params},'*');
    });
  }
  window.addEventListener('message',event=>{
    if(event.source!==window.parent || !event.data || event.data.jsonrpc!=='2.0') return;
    const message=event.data;
    if(requests.has(message.id)) {
      const pending=requests.get(message.id);clearTimeout(pending.timer);requests.delete(message.id);
      if(message.error) pending.reject(new Error(message.error.message || 'Host request denied')); else pending.resolve(message.result);
    }
    if(message.method==='ui/notifications/host-context-changed') context(message.params);
    if(message.method==='ui/notifications/tool-result' && !busy) refresh().catch(e=>notice(e.message,true));
    if(message.method==='ui/notifications/request-teardown') { sceneDispose(); for(const p of requests.values()) clearTimeout(p.timer); }
  });
  const routes = {
    freight_workspace:()=>['GET','/workspace'], freight_import:a=>['POST','/import',a.batch],
    freight_optimize_operator:a=>['POST','/optimize',a.request], freight_vehicle:a=>['PUT','/vehicles',a.change],
    freight_review:a=>['POST','/plans/'+encodeURIComponent(a.plan_id)+'/approve',a.action],
    freight_booking_create:a=>['POST','/bookings',a.request],
    freight_booking_action:a=>['POST','/bookings/'+encodeURIComponent(a.booking_id)+'/actions',a.action],
    freight_manifest:a=>['GET','/plans/'+encodeURIComponent(a.plan_id)+'/manifest'],
    freight_offline_bundle:a=>['GET','/plans/'+encodeURIComponent(a.plan_id)+'/offline'],
    freight_driver_event:a=>['POST','/vehicles/'+encodeURIComponent(a.vehicle_id)+'/events',a.event],
    freight_demo:()=>['POST','/demo'],
    freight_dat_open:()=>['POST','/dat/open'],freight_dat_capture:()=>['POST','/dat/capture']
  };
  async function call(name,args={}) {
    if(offline) throw new Error('This is an offline, read-only manifest. Reconnect to change the journey.');
    if(bridge) {
      const result=await rpc('tools/call',{name,arguments:args});
      if(result.isError) throw new Error(result.content?.find(c=>c.type==='text')?.text || 'Tool failed');
      return result.structuredContent || JSON.parse(result.content.find(c=>c.type==='text').text);
    }
    const [method,path,body]=routes[name](args);
    const response=await fetch('/v1/freight'+path,{method,headers:{Authorization:'Bearer '+token,'Content-Type':'application/json'},body:body===undefined?undefined:JSON.stringify(body),cache:'no-store'});
    const result=await response.json();
    if(!response.ok) { if(response.status===401){token='';$('connect').hidden=false;} throw new Error(typeof result.detail==='string'?result.detail:'The input did not pass validation.'); }
    return result;
  }
  async function action(task,label='Working…') {
    if(busy) return;
    busy=true; document.querySelectorAll('button').forEach(b=>{if(!b.closest('dialog'))b.disabled=true;});notice(label);
    try{await task();}catch(error){notice(error.message,true);}finally{busy=false;document.querySelectorAll('button').forEach(b=>b.disabled=false);$('review').disabled=offline||selected?.approval_state==='invalidated';$('manifest').disabled=offline;$('offline-bundle').disabled=offline;$('next-stop').disabled=offline||selected?.approval_state!=='approved';datControls();resize();}
  }
  function datControls(){const ready=!!workspace?.status?.dat?.configured && (phoneDat || (!phoneBrowser && workspace?.status?.dat?.state!=='phone_capture_only'));$('dat-open').disabled=busy||offline||!ready;$('dat-capture').disabled=busy||offline||!ready;}
  async function refresh() {
    if(offline) return;
    workspace=await call('freight_workspace');
    const old=selected?.id;
    selected=workspace.plans.find(p=>p.id===old) || ((!driver||!old)?workspace.plans[0]:null) || null;
    if(driver&&old&&!selected)notice('Your viewed plan expired or changed. Return to Dispatcher view to review a new journey.',true);
    $('connect').hidden=true; $('app').hidden=false; $('connection').textContent=bridge?'Connected through Allternit':'Connected locally';
    render();
  }
  function render() {
    document.body.classList.toggle('driver',driver);
    $('mode').textContent=driver?'Dispatcher view':'Driver view';document.querySelector('.intro .eyebrow').textContent=driver?'DRIVER MANIFEST':'DISPATCH WORKSPACE';
    $('title').textContent=driver?'One task at a time.':'A clear plan for the road ahead.';
    $('subtitle').textContent=driver?'Inspect cargo and the versioned manifest while parked.':'Compare contribution, time and empty miles before you commit.';
    const rows=workspace?.candidates || [], plans=workspace?.plans || [];
    const dat=workspace?.status?.dat;
    $('dat-panel').hidden=offline;
    $('dat-state').textContent=phoneDat?'iPhone browser':dat?.state || 'Unavailable';
    $('dat-message').textContent=phoneDat?'Open DAT inside Allternit, sign in yourself, and select your search. Return here and capture visible rows.':phoneBrowser?'This Allternit version has no iPhone DAT bridge. Install the Freight-enabled native build before using DAT here.':dat?.message || 'DAT is not configured in this runtime. The carrier must supply their written-approval reference in the local source policy.';
    const capture=phoneCapture || dat?.last_capture;
    $('dat-captured').textContent=capture?`${capture.count} visible rows captured at ${new Date(capture.at).toLocaleString()}. Partial result set; offers expire under source policy.`:'No DAT results have been captured.';
    datControls();
    const best=offline?null:plans.filter(p=>p.approval_state!=='invalidated').sort((a,b)=>b.profit_cents-a.profit_cents)[0];$('metrics').hidden=offline;
    $('metrics').innerHTML=[['Local offers',rows.length,'Authorized current observations'],['Best estimated contribution',best?money(best.profit_cents):'—','Includes speculative quoted revenue'],['Confirmed revenue',best?money(best.confirmed_revenue_cents):'—','Confirmed commitments and rates only'],['Empty miles',best?miles(best.empty_distance_m):'—','Measured from the proposed stop order']].map(([label,value,sub])=>`<div class="metric"><span>${esc(label)}</span><strong>${esc(value)}</strong><small>${esc(sub)}</small></div>`).join('');
    const chosen=$('vehicle').value;
    $('vehicle').innerHTML=(workspace?.vehicles || []).map(v=>`<option value="${esc(v.id)}">${esc(v.id)} · v${v.version}</option>`).join('') || '<option value="">Register a vehicle first</option>';
    if(chosen) $('vehicle').value=chosen;
    if(!$('vehicle').value && workspace?.vehicles?.length) $('vehicle').selectedIndex=0;
    $('offers').innerHTML=rows.map(row=>{const o=row.observation,s=o.payload;return `<tr><td><label><input type="checkbox" class="offer-check" value="${esc(row.id)}" checked>${esc(o.source)} · ${esc(o.external_id)}</label><small>Observed ${esc(new Date(o.observed_at).toLocaleString())}</small></td><td>${esc(s.pickup.address||'Unknown')} → ${esc(s.delivery.address||'Unknown')}</td><td>${s.rate_cents===null?'Unknown':money(s.rate_cents)} <span class="muted">${esc(s.rate_status)}</span></td><td>${s.exclusive_use===true?'Exclusive use':s.coloading_permitted===true?'Co-loading permitted':'Terms unknown'}</td><td><span class="tag">${esc(row.freshness)}</span><small>Expires ${esc(new Date(o.permitted_expiry).toLocaleTimeString())}</small></td></tr>`}).join('') || '<tr><td colspan="5">No offers yet. Import an authorized JSON batch or load the synthetic journey.</td></tr>';
    $('plan-count').textContent=plans.length+' current plan'+(plans.length===1?'':'s');
    $('options').innerHTML=(offline?[]:plans).map(p=>`<article class="option ${p.id===selected?.id?'selected':''}" data-plan="${esc(p.id)}"><div class="option-label">${esc(p.objective==='profit'?'Contribution':p.objective==='turnaround'?'Turnaround':'Low empty miles')}</div><strong class="profit">${money(p.profit_cents)}</strong><span class="muted">estimated contribution / journey</span><div class="small-grid"><div><strong>${hours(p.duration_seconds)}</strong><span>Journey time</span></div><div><strong>${miles(p.empty_distance_m)} mi</strong><span>Empty distance</span></div><div><strong>${money(p.confirmed_revenue_cents)}</strong><span>Confirmed revenue</span></div><div><strong>${money(p.speculative_revenue_cents)}</strong><span>Speculative revenue</span></div></div><span class="tag">${esc(p.approval_state)} · ${p.matrix_kind==='synthetic'?'synthetic estimates':'road matrix'}</span><p class="caption">${p.stop_ids.length-2} cargo stops · v${p.version} · ${miles(p.distance_m)} total miles</p><button data-inspect="${esc(p.id)}">Inspect journey</button></article>`).join('') || '<div class="empty">No journey has been computed. Select offers and Optimize journey to compare independently validated arrangements.</div>';
    document.querySelectorAll('[data-inspect]').forEach(button=>button.onclick=()=>{selected=plans.find(p=>p.id===button.dataset.inspect);step=0;render();$('journey').scrollIntoView({block:'start'});});
    $('journey').hidden=!selected; $('driver-checklist').hidden=!driver;
    if(selected){if(driver&&!offline)step=Math.min((workspace.driver?.find(d=>d.plan_id===selected.id)?.completed_stop_ids.length||0),selected.stops.length-1);renderJourney();}
    renderBookings();
    $('exclusions').innerHTML=lastSearch?`<ul>${lastSearch.excluded.map(x=>`<li>${esc(x.id.slice(0,12))}: ${esc(x.reason)}</li>`).join('')}</ul><pre>${esc(JSON.stringify(lastSearch.attempts,null,2))}</pre>`:'Run an optimization to see filtering and solver outcomes.';
    $('clock').textContent=offline?'Offline · check manifest expiry':new Date(workspace?.server_time||Date.now()).toLocaleString();
    resize();
  }
  function renderJourney() {
    const p=selected;step=Math.min(step,Math.max(0,p.stops.length-1));
    $('journey-title').textContent=(offline?'Offline manifest':'Journey '+p.id.slice(-6))+' · v'+p.version;
    $('blockers').textContent=(p.execution_blockers||p.restrictions||[]).join(' · ');
    $('review').disabled=offline||p.approval_state==='invalidated';
    $('manifest').disabled=offline;$('offline-bundle').disabled=offline;
    $('stop-slider').max=String(p.stops.length-1);$('stop-slider').value=String(step);
    $('stops').innerHTML=p.stops.map((s,i)=>`<li class="${step===i?'active':''}" tabindex="0" role="button" data-stop="${i}"><span class="stop-dot">${i+1}</span><div><strong>${esc(s.action.toUpperCase())} · ${esc(s.location.address||'Unknown location')}</strong><small>${new Date(s.arrival_at).toLocaleString()} · ${s.onboard_after.length} shipments onboard</small></div></li>`).join('');
    document.querySelectorAll('[data-stop]').forEach(el=>{const choose=()=>{step=Number(el.dataset.stop);renderJourney();};el.onclick=choose;el.onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();choose();}};});
    const stop=p.stops[step];$('stop-name').textContent=stop.action+' · '+(stop.location.address||'');
    const active=new Set(stop.onboard_after), placements=p.placements.filter(x=>active.has(x.shipment_id));
    $('cargo-caption').textContent=placements.length+' pieces onboard';
    $('cargo-list').innerHTML=placements.map(x=>`<div class="cargo-item"><strong>${esc(x.piece_id)} · ${esc(x.orientation)}</strong><span>${esc(x.instructions)}</span></div>`).join('') || '<p class="caption">Cargo area empty at this stop.</p>';
    const record=workspace?.vehicles?.find(v=>v.id===p.vehicle_id);
    drawTwin(record?.vehicle||p.vehicle, placements).catch(()=>{$('twin').textContent='3D is unavailable on this device. Use the exact placement checklist below.';});
    drawMap(p.stops);
    $('details').innerHTML=`<dl>${Object.entries(p.cost_breakdown_cents||{}).map(([k,v])=>`<div><dt>${esc(k.replaceAll('_',' '))}</dt><dd>${money(v)}</dd></div>`).join('')}</dl><ul>${[...(p.assumptions||[]),...(p.execution_blockers||p.restrictions||[])].map(t=>`<li>${esc(t)}</li>`).join('')}<li>Manifest expiry: ${esc(new Date(p.expires_at).toLocaleString())}</li></ul>`;
    $('next-task').textContent=stop.action.toUpperCase()+': '+(stop.location.address||'Unknown location');
    $('checks').innerHTML=['Actual piece IDs and dimensions match','Vehicle limits and securement checked','Access path is clear and cargo is stable'].map(t=>`<label class="check"><input type="checkbox" class="driver-check">${t}</label>`).join('');
    $('parked').checked=false;$('discrepancy').value='';$('driver-result').textContent='';
    $('next-stop').disabled=offline||selected?.approval_state!=='approved';
  }
  function drawMap(stops) {
    const points=stops.filter(s=>s.location.latitude!=null&&s.location.longitude!=null);
    if(!points.length){$('route-map').textContent='Coordinates unavailable';return;}
    const lats=points.map(p=>p.location.latitude), lons=points.map(p=>p.location.longitude);
    const loX=Math.min(...lons),hiX=Math.max(...lons),loY=Math.min(...lats),hiY=Math.max(...lats);
    const xy=s=>[35+(s.location.longitude-loX)/Math.max(.01,hiX-loX)*350,145-(s.location.latitude-loY)/Math.max(.01,hiY-loY)*110];
    $('route-map').innerHTML=`<svg viewBox="0 0 420 190" aria-label="Schematic stop order, not road navigation"><path d="${points.map((p,i)=>(i?'L':'M')+xy(p).join(' ')).join(' ')}" fill="none" stroke="#6c9f8b" stroke-width="2" stroke-dasharray="5 4"/>${points.filter((p,i)=>points.findIndex(q=>q.location.latitude===p.location.latitude&&q.location.longitude===p.location.longitude)===i).map((p)=>{const[x,y]=xy(p);const label=points.map((q,i)=>q.location.latitude===p.location.latitude&&q.location.longitude===p.location.longitude?i+1:null).filter(Boolean).join(', ');return `<circle cx="${x}" cy="${y}" r="6" fill="#246c59"/><text x="${x+10}" y="${y-8}" font-size="10" fill="currentColor">${esc(label)}</text>`;}).join('')}</svg><span class="map-caption">Geographic schematic · straight lines are not drivable routes</span>`;
  }
  async function drawTwin(vehicle, placements) {
    const generation=++twinGeneration;sceneDispose();const target=$('twin');target.replaceChildren();
    const T=await window.THREE_READY;if(generation!==twinGeneration)return;if(!T) throw new Error('3D renderer unavailable');
    const cargo=vehicle?.cargo;if(!cargo)throw new Error('Vehicle dimensions unknown');
    const scene=new T.Scene(),camera=new T.PerspectiveCamera(38,target.clientWidth/target.clientHeight,10,30000);
    const renderer=new T.WebGLRenderer({antialias:true,alpha:true});renderer.setPixelRatio(Math.min(2,devicePixelRatio));renderer.setSize(target.clientWidth,target.clientHeight);target.append(renderer.domElement);
    const group=new T.Group();scene.add(group);const geometries=[],materials=[];
    function box(l,h,w,x,y,z,color,wire=false){const geometry=new T.BoxGeometry(l,h,w);geometries.push(geometry);let mesh;if(wire){const edges=new T.EdgesGeometry(geometry);geometries.push(edges);const material=new T.LineBasicMaterial({color,transparent:true,opacity:.6});materials.push(material);mesh=new T.LineSegments(edges,material);}else{const material=new T.MeshBasicMaterial({color});materials.push(material);mesh=new T.Mesh(geometry,material);}mesh.position.set(x,y,z);group.add(mesh);}
    box(cargo.length_mm,cargo.height_mm,cargo.width_mm,cargo.length_mm/2,cargo.height_mm/2,cargo.width_mm/2,0x9aafaa,true);
    box(cargo.length_mm,12,cargo.width_mm,cargo.length_mm/2,-10,cargo.width_mm/2,0xd5dfda);
    const candidates=workspace?.candidates||[];const palette=[0x6b9e89,0xd9ad6c,0x7b9cb7,0xb397b2,0x98b37c];
    placements.forEach((p,i)=>{const piece=candidates.find(c=>c.id===p.shipment_id)?.observation.payload.pieces.find(x=>x.id===p.piece_id)||selected.pieces?.[p.shipment_id]?.find(x=>x.id===p.piece_id);const d=piece?Object.fromEntries([['L',piece.length_mm],['W',piece.width_mm],['H',piece.height_mm]]):null;if(!d)return;const dims=[...p.orientation].map(x=>d[x]);box(dims[0],dims[2],dims[1],p.x_mm+dims[0]/2,p.z_mm+dims[2]/2,p.y_mm+dims[1]/2,palette[i%palette.length]);});
    for(const o of vehicle?.obstacles||[]) box(o.length_mm,o.height_mm,o.width_mm,o.x_mm+o.length_mm/2,o.z_mm+o.height_mm/2,o.y_mm+o.width_mm/2,0xa5adb0);
    let angle=.85;const render=()=>{camera.position.set(cargo.length_mm/2+Math.cos(angle)*6000,4200,cargo.width_mm/2+Math.sin(angle)*6000);camera.lookAt(cargo.length_mm/2,600,cargo.width_mm/2);renderer.render(scene,camera);};
    let dragging=false,lastX=0;const canvas=renderer.domElement;
    canvas.onpointerdown=e=>{dragging=true;lastX=e.clientX;canvas.setPointerCapture(e.pointerId);};
    canvas.onpointermove=e=>{if(dragging){angle+=(e.clientX-lastX)*.008;lastX=e.clientX;render();}};canvas.onpointerup=()=>dragging=false;
    const observer=new ResizeObserver(()=>{if(!target.clientWidth||!target.clientHeight)return;camera.aspect=target.clientWidth/target.clientHeight;camera.updateProjectionMatrix();renderer.setSize(target.clientWidth,target.clientHeight);render();});observer.observe(target);render();
    sceneDispose=()=>{observer.disconnect();geometries.forEach(g=>g.dispose());materials.forEach(m=>m.dispose());renderer.dispose();renderer.forceContextLoss();canvas.remove();};
  }
  function renderBookings() {
    const p=selected, rows=(workspace?.bookings||[]).filter(b=>b.plan_id===p?.id);
    $('booking-section').hidden=!p||offline;
    const ids=p?.source_versions?Object.keys(p.source_versions):[];
    $('bookings').innerHTML=ids.map(sid=>{const b=rows.find(x=>x.shipment_id===sid);if(!b)return `<div class="booking-row"><span>${esc(sid.slice(0,12))}</span><button data-book="${esc(sid)}">Open booking simulator</button></div>`;
      const actions={candidate:[['verify','Record availability & terms']],verified:[['submit_for_approval','Request approval']],approval_pending:b.approval?[['request','Simulate request']]:[['approve','Approve sandbox request']],requested:[['reconcile','Reconcile outcome']],uncertain:[['reconcile','Reconcile without retry']],confirmed:[],rejected:[],cancelled:[]}[b.state]||[];
      return `<div class="booking-row"><span class="tag">SANDBOX · ${esc(b.state)}</span> <span class="muted">${esc(sid.slice(0,12))} · v${b.version}</span><div class="toolbar">${actions.map(([a,label])=>`<button data-booking="${esc(b.id)}" data-action="${a}">${label}</button>`).join('')}${b.state!=='cancelled'?`<button data-booking="${esc(b.id)}" data-action="cancel">Cancel simulator</button>`:''}</div><p>${b.state==='uncertain'?'Uncertain outcome: no automatic retry. Record reconciliation evidence.':'No broker was contacted. No real load was booked.'}</p></div>`;}).join('');
    document.querySelectorAll('[data-book]').forEach(button=>button.onclick=()=>action(async()=>{await call('freight_booking_create',{request:{plan_id:p.id,shipment_id:button.dataset.book}});await refresh();notice('Booking simulator opened. No external contact occurred.');}));
    document.querySelectorAll('[data-booking]').forEach(button=>button.onclick=()=>action(async()=>{const b=rows.find(x=>x.id===button.dataset.booking),a=button.dataset.action;const evidence=await ask(a==='reconcile'?'Reconcile sandbox outcome':'Record operator evidence',a==='reconcile'?'First line: confirmed, rejected or uncertain. Remaining text: confirmation evidence.':'Describe the availability, terms or explicit approval you reviewed.');if(evidence===null)return;let result=null,text=evidence;if(a==='reconcile'){const lines=evidence.split('\n');result=lines.shift().trim();text=lines.join('\n');if(!['confirmed','rejected','uncertain'].includes(result))throw new Error('Use confirmed, rejected or uncertain on the first line.');}await call('freight_booking_action',{booking_id:b.id,action:{action:a,expected_version:b.version,evidence:text,idempotency_key:Array.from(crypto.getRandomValues(new Uint8Array(16)),v=>v.toString(16).padStart(2,'0')).join(''),result}});await refresh();notice('Sandbox state updated. No external request occurred.');}));
  }
  function ask(title,description,value='') { $('dialog-title').textContent=title;$('dialog-description').textContent=description;$('dialog-input').value=value;$('dialog').showModal();return new Promise(resolve=>dialogResolve=resolve); }
  $('dialog-form').onsubmit=e=>{e.preventDefault();$('dialog').close();dialogResolve?.($('dialog-input').value);dialogResolve=null;};
  $('dialog-cancel').onclick=()=>{$('dialog').close();dialogResolve?.(null);dialogResolve=null;};
  $('dialog').oncancel=()=>{dialogResolve?.(null);dialogResolve=null;};
  $('connect-form').onsubmit=e=>{e.preventDefault();token=$('token').value;$('token').value='';action(async()=>{await refresh();notice('Connected. Tokens remain in memory and are never stored.');});};
  $('refresh').onclick=()=>action(async()=>{await refresh();notice('Current local state loaded.');});
  setInterval(()=>{if(workspace&&!offline){const current=workspace.candidates.filter(c=>Date.parse(c.observation.permitted_expiry)>Date.now());if(current.length!==workspace.candidates.length){workspace.candidates=current;render();notice('Expired offers were removed. Capture current authorized data before planning again.');}}},1000);
  $('dat-open').onclick=()=>action(async()=>{if(phoneDat){await rpc('ui/freight-dat/open');notice('Sign in to DAT in Allternit’s Browser, open your load search, then return here to capture.');}else{await call('freight_dat_open');await refresh();notice('Sign in yourself in the dedicated DAT browser, then capture visible results.');}},'Opening DAT sign-in…');
  $('dat-capture').onclick=()=>action(async()=>{let result;if(phoneDat){const response=await rpc('ui/freight-dat/capture');if(response.isError)throw new Error(response.content?.find(c=>c.type==='text')?.text || 'DAT capture failed.');result=response.structuredContent || JSON.parse(response.content.find(c=>c.type==='text').text);phoneCapture={count:result.captured,at:result.observed_at};}else result=await call('freight_dat_capture');await refresh();notice(result.message || result.status?.message || 'Visible DAT results captured. Missing facts remain unknown.');},'Capturing visible DAT results…');
  $('mode').onclick=()=>{driver=!driver;if(workspace)render();};
  $('seed').onclick=()=>action(async()=>{if(bridge)throw new Error('Load fixtures through the local operator app or freight_import tool.');await call('freight_demo');await refresh();notice('Synthetic journey loaded. All distances, cargo and rates are illustrative.');});
  $('optimize').onclick=()=>action(async()=>{const ids=[...document.querySelectorAll('.offer-check:checked')].map(x=>x.value);if(!ids.length)throw new Error('Select at least one offer.');const request={vehicle_id:$('vehicle').value,candidate_ids:ids,matrix_kind:$('routing').value,maximum_alternatives:3};lastSearch=await call('freight_optimize_operator',{request});await refresh();notice(lastSearch.plans.length?lastSearch.plans.length+' validated arrangements found. Review the assumptions and source freshness.':'No validated arrangement found. Expand the search details for reasons.');},'Solving routes and validating each cargo state…');
  $('review').onclick=()=>action(async()=>{if(!selected)return;const evidence=await ask('Review this sandbox journey','Record the source terms, assumptions and cargo checks you reviewed. Review does not authorize vehicle operation.');if(evidence===null)return;await call('freight_review',{plan_id:selected.id,action:{expected_version:selected.version,evidence}});await refresh();notice('Sandbox plan reviewed. It remains non-executable.');});
  $('manifest').onclick=()=>action(async()=>{const data=await call('freight_manifest',{plan_id:selected.id});const text=JSON.stringify(data,null,2);if(bridge){await rpc('ui/download-file',{contents:[{type:'resource',resource:{uri:'file:///freight-manifest.json',mimeType:'application/json',text}}]});}else{const link=document.createElement('a');link.href=URL.createObjectURL(new Blob([text],{type:'application/json'}));link.download='freight-manifest-'+data.version+'.json';link.click();setTimeout(()=>URL.revokeObjectURL(link.href),1000);}notice('Versioned sandbox manifest exported. Its expiry still applies offline.');});
  $('edit-vehicle').onclick=()=>action(async()=>{const current=workspace.vehicles.find(v=>v.id===$('vehicle').value);const value=await ask('Register vehicle measurements','Supply the Vehicle JSON. Leave unknown fields null. Actual limits need physical verification.',JSON.stringify(current?.vehicle||{id:'vehicle-1'},null,2));if(value===null)return;await call('freight_vehicle',{change:{vehicle:JSON.parse(value),expected_version:current?.version||0}});await refresh();notice('Vehicle saved. Existing plans require review after a measurement change.');});
  $('import-file').onchange=e=>action(async()=>{const file=e.target.files[0];if(!file)return;if(file.size>8*1024*1024)throw new Error('Import exceeds 8 MiB.');await call('freight_import',{batch:JSON.parse(await file.text())});await refresh();notice('Authorized observations imported.');e.target.value='';});
  $('stop-slider').oninput=e=>{step=Number(e.target.value);renderJourney();};
  $('next-stop').onclick=()=>{if(offline)return;if(!$('parked').checked||[...document.querySelectorAll('.driver-check')].some(c=>!c.checked)){ $('driver-result').textContent='Complete the parked inspection and every checklist item first.';return;}const discrepancy=$('discrepancy').value.trim();action(async()=>{const stop=selected.stops[step];let record=workspace.driver?.find(d=>d.plan_id===selected.id);async function send(kind,evidence,piece_ids=[]){record=await call('freight_driver_event',{vehicle_id:selected.vehicle_id,event:{plan_id:selected.id,manifest_version:selected.version,expected_version:record?.version||0,stop_id:stop.id,kind,parked:true,evidence,piece_ids,idempotency_key:Array.from(crypto.getRandomValues(new Uint8Array(16)),v=>v.toString(16).padStart(2,'0')).join('')}});}if(discrepancy){await send('discrepancy',discrepancy);await refresh();notice('Discrepancy saved. This plan is invalidated; stop and obtain a reviewed replan.',true);return;}if(stop.action==='pickup'||stop.action==='delivery')await send('cargo_verified','Operator completed the parked piece/measurement/securement checklist',selected.placements.filter(p=>p.shipment_id===stop.shipment_id).map(p=>p.piece_id));await send('stop_completed','Operator completed the parked sandbox task checklist');await refresh();notice('Sandbox task recorded against this manifest version. It is not proof of a live delivery.');});};
  function loadOffline(m){if(m.schema_version!==1||m.sandbox!==true||m.executable!==false||!Array.isArray(m.stops)||!Array.isArray(m.placements)||!Number.isInteger(m.version)||!Number.isFinite(Date.parse(m.expires_at)))throw new Error('This is not a supported sandbox manifest.');if(Date.parse(m.expires_at)<=Date.now())throw new Error('Manifest expired. Reconnect to refresh the plan.');offline=true;driver=true;selected={...m,id:m.plan_id,approval_state:'approved',execution_blockers:m.restrictions};workspace={vehicles:[],candidates:[],plans:[selected],bookings:[]};$('connect').hidden=true;$('app').hidden=false;$('connection').textContent='Offline · read-only';render();notice('Offline sandbox manifest. Version and expiry are fixed; it cannot confirm the current server plan.');}
  $('manifest-file').onchange=e=>action(async()=>{const file=e.target.files[0];if(!file)return;if(file.size>8*1024*1024)throw new Error('Manifest exceeds 8 MiB.');loadOffline(JSON.parse(await file.text()));});
  $('offline-bundle').onclick=()=>action(async()=>{const bundle=await call('freight_offline_bundle',{plan_id:selected.id});if(bridge){await rpc('ui/download-file',{contents:[{type:'resource',resource:{uri:'file:///freight-driver.html',mimeType:'text/html',text:bundle.html}}]});}else{const link=document.createElement('a');link.href=URL.createObjectURL(new Blob([bundle.html],{type:'text/html'}));link.download=bundle.filename;link.click();setTimeout(()=>URL.revokeObjectURL(link.href),1000);}notice('Self-contained driver app saved. It can reopen without a server and stays read-only until expiry.');});
  function resize(){if(bridge)window.parent.postMessage({jsonrpc:'2.0',method:'ui/notifications/size-changed',params:{width:innerWidth,height:Math.min(3000,document.documentElement.scrollHeight)}},'*');}
  new ResizeObserver(resize).observe(document.body);
  window.addEventListener('pagehide',()=>sceneDispose());
  setInterval(()=>{if(selected&&Date.parse(selected.expires_at)<=Date.now()){sceneDispose();selected=null;['stops','cargo-list','route-map','details','bookings'].forEach(id=>$(id).replaceChildren());if(offline){workspace=null;offline=false;$('app').hidden=true;$('connect').hidden=false;$('connection').textContent='Manifest expired';}else{workspace.plans=workspace.plans.filter(p=>Date.parse(p.expires_at)>Date.now());workspace.candidates=workspace.candidates.filter(c=>Date.parse(c.observation.permitted_expiry)>Date.now());render();}notice('The viewed plan expired. Refresh authorized source data and review a new journey.',true);}},1000);
  const embedded=$('freight-offline-manifest');
  if(embedded){try{loadOffline(JSON.parse(embedded.textContent));}catch(error){$('connect').hidden=false;$('app').hidden=true;notice(error.message,true);}}
  else if(window.parent!==window || window.__allternitMcpHost || window.__allternitHost) {
    bridge=true;$('connect').hidden=true;$('app').hidden=false;
    action(async()=>{const result=await rpc('ui/initialize',{appInfo:{name:'Allternit Freight',version:'0.2.0'},appCapabilities:{},protocolVersion:'2026-01-26'});context(result.hostContext);phoneDat=result.hostCapabilities?.experimental?.['allternit.freightDat']?.version===1;window.parent.postMessage({jsonrpc:'2.0',method:'ui/notifications/initialized'},'*');await refresh();notice('Connected through your Allternit host. DAT needs operator sign-in and source approval; bookings are simulated.');},'Connecting to your Allternit host…');
  }
})();
