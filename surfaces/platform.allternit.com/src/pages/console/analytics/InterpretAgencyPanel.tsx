import { useEffect, useRef, useState } from 'react';
import { api } from '@/lib/api-client';
import type { Agency, AgencyPolicy, AgencyStaff, VocabularyTerm } from '@/lib/interpret-agency-contract';

const languages={en:'English',so:'Somali',am:'Amharic',om:'Oromo',ar:'Arabic',es:'Spanish'};
const initial:AgencyPolicy={displayName:'',enabled:false,allowGuests:false,directoryListed:false,retentionDays:7,monthlyCapMicrousd:0,terminology:[]};
const panel='rounded-xl border border-solid border-[var(--border-subtle)] bg-[var(--bg-secondary)] p-4 space-y-3';
const field='rounded-lg border border-[var(--border-subtle)] bg-[var(--bg-primary)] p-2 text-[var(--text-primary)]';
/** Caller identity comes from the active org token; the server derives the payer. */
export function InterpretAgencyPanel({orgId}:{orgId:string}){
 const [guestCap,setGuestCap]=useState('');
 const [checklist,setChecklist]=useState<Record<string,string>>({});
 const [agency,setAgency]=useState<Agency|null>(null);const [policy,setPolicy]=useState<AgencyPolicy>(initial);
 const [staff,setStaff]=useState<AgencyStaff[]>([]);const [error,setError]=useState('');const [notice,setNotice]=useState('');
 const [loading,setLoading]=useState(true);const [busy,setBusy]=useState(false);
 const [userId,setUserId]=useState('');const [name,setName]=useState('');const [role,setRole]=useState<AgencyStaff['role']>('interpreter');const [pairs,setPairs]=useState<string[]>([]);
 const [cap,setCap]=useState('0');const [usage,setUsage]=useState<{spentMicrousd:number;reservedMicrousd:number}|null>(null);
 const [term,setTerm]=useState<VocabularyTerm>({sourceLanguage:'en',targetLanguage:'so',source:'',target:''});
 const scope=useRef(new AbortController());const keys=useRef(new Map<string,string>());const path=`/api/v1/orgs/${encodeURIComponent(orgId)}/interpret`;
 const failure=(e:unknown)=>{if(!scope.current.signal.aborted)setError(e instanceof Error?e.message:'Could not load agency settings.');};
 const load=async()=>{
  const signal=scope.current.signal;
  const a=await api.getHosted<Agency>(path,scope.current.signal);signal.throwIfAborted();setAgency(a);setPolicy(a.policy);setCap(String(a.policy.monthlyCapMicrousd/1e6));
  setGuestCap(a.policy.guestMaxSpendMicrousd===undefined?'':String(a.policy.guestMaxSpendMicrousd/1e6));
  const status=await api.getHosted<{items:Record<string,string>}>(path+'/setup-status',signal);
  signal.throwIfAborted(); setChecklist(status.items);
  if(a.canManage){const [s,u]=await Promise.all([api.getHosted<{items:AgencyStaff[]}>(path+'/staff',scope.current.signal),api.getHosted<{spentMicrousd:number;reservedMicrousd:number}>(path+'/usage',scope.current.signal)]);signal.throwIfAborted();setStaff(s.items);setUsage(u);}
 };
 useEffect(()=>{const controller=new AbortController();scope.current=controller;setAgency(null);setPolicy(initial);setGuestCap('');setCap('0');setUsage(null);setChecklist({});setStaff([]);setError('');setLoading(true);setNotice('');keys.current.clear();void load().catch(failure).finally(()=>{if(!controller.signal.aborted)setLoading(false);});return()=>controller.abort();},[orgId]);
 const write=async<T,>(suffix:string,body:unknown):Promise<T>=>{
  const encoded=JSON.stringify(body);const signature=path+suffix+encoded+String(agency?.revision??0);const key=keys.current.get(signature)??crypto.randomUUID();keys.current.set(signature,key);
  const value=await api.mutateHosted<T>('PUT',path+suffix,body,key,agency?.revision??0,scope.current.signal);keys.current.delete(signature);return value;
 };
 const action=async(work:()=>Promise<void>)=>{if(busy)return;setBusy(true);setError('');setNotice('');try{await work();await load();setNotice('Saved.');}catch(e){failure(e);}finally{if(!scope.current.signal.aborted)setBusy(false);}};
 const savePolicy=()=>void action(async()=>{const amount=Number(cap);if(!Number.isFinite(amount)||amount<0||amount>1e6||!Number.isSafeInteger(Math.round(amount*1e6)))throw new Error('Enter a valid monthly USD cap.');const guest=Math.round(Number(guestCap)*1e6);
 if(policy.allowGuests&&(!Number.isSafeInteger(guest)||guest<=0||guest>1e9))throw new Error('Enter a positive guest limit up to $1,000.');
 await write('',{...policy,guestMaxSpendMicrousd:policy.allowGuests?guest:0,monthlyCapMicrousd:Math.round(amount*1e6)});});
 if(loading)return <section className={panel} role="status">Loading agency settings…</section>;
 return <section className={panel}><h2>Agency workspace</h2><p>These controls apply to the selected organization. Its funding account is bound by the service when an organization admin creates the workspace.</p>
 {Object.keys(checklist).length>0&&<details><summary>Setup checklist</summary><ul>{Object.entries(checklist).map(([item,state])=><li key={item}>{item} · {state}</li>)}</ul></details>}
 {error&&<p role="alert">{error}</p>}{notice&&<p role="status">{notice}</p>}
 <a href="https://ai.allternit.com/interpret/desk" target="_blank" rel="noopener noreferrer">Open interpreter desk</a>
 {(!agency||agency.canManage)&&<fieldset disabled={busy} className="space-y-3"><label className="block">Agency name<input className={field+' block w-full'} value={policy.displayName} maxLength={100} onChange={e=>setPolicy(p=>({...p,displayName:e.target.value}))}/></label>
 <label className="block"><input type="checkbox" checked={policy.enabled} onChange={e=>setPolicy(p=>({...p,enabled:e.target.checked}))}/> Enable the workspace after service setup and evaluation</label>
 <label className="block"><input type="checkbox" checked={policy.directoryListed} onChange={e=>setPolicy(p=>({...p,directoryListed:e.target.checked}))}/> List this agency for interpreter requests</label>
 <label className="block"><input type="checkbox" checked={policy.allowGuests} onChange={e=>setPolicy(p=>({...p,allowGuests:e.target.checked}))}/> Allow guests in agency conversations</label>
 <label className="block">Maximum per guest (USD)<input className={field+' block'} disabled={!policy.allowGuests} type="number" min="0" step="0.01" max="1000" value={guestCap} onChange={e=>setGuestCap(e.target.value)}/></label>
 <fieldset><legend>Agency languages</legend>{(Object.keys(languages) as (keyof typeof languages)[]).map(l=><label key={l} className="mr-3"><input type="checkbox" checked={(policy.languages??[]).includes(l)} onChange={e=>{const selected=e.target.checked;setPolicy(p=>({...p,languages:selected?[...(p.languages??[]),l]:(p.languages??[]).filter(item=>item!==l)}));}}/> {languages[l]}</label>)}</fieldset>
 <label className="block">Maximum monthly interpretation spend (USD)<input className={field+' block'} type="number" min="0" step="0.01" value={cap} onChange={e=>setCap(e.target.value)}/></label><small>A cap of zero blocks funded usage. This is an operating limit, not a subscription price or wallet top-up.</small>
 <label className="block">Session retention in days<input className={field+' block'} type="number" min="1" max="30" value={policy.retentionDays} onChange={e=>setPolicy(p=>({...p,retentionDays:Number(e.target.value)}))}/></label>
 <button className={field} disabled={!policy.displayName.trim()} onClick={savePolicy}>{agency?'Save policy':'Create agency workspace'}</button></fieldset>}
 {usage&&<p>Settled interpretation spend: ${(usage.spentMicrousd/1e6).toFixed(6)} · Reserved: ${(usage.reservedMicrousd/1e6).toFixed(6)}</p>}
 {agency?.canManage&&<>
 <h3>Approved vocabulary</h3><p>Terms guide translation. They cannot issue agent instructions. Vocabulary is bounded to 8,000 UTF-8 bytes.</p>
 <div className="flex flex-wrap gap-2">{(['sourceLanguage','targetLanguage'] as const).map(key=><label key={key}>{key==='sourceLanguage'?'From':'Into'}<select className={field+' block'} value={term[key]} onChange={e=>setTerm(t=>({...t,[key]:e.target.value}))}>{Object.entries(languages).map(([code,label])=><option key={code} value={code}>{label}</option>)}</select></label>)}<label>Source term<input className={field+' block'} value={term.source} maxLength={200} onChange={e=>setTerm(t=>({...t,source:e.target.value}))}/></label><label>Approved translation<input className={field+' block'} value={term.target} maxLength={200} onChange={e=>setTerm(t=>({...t,target:e.target.value}))}/></label><button className={field} disabled={!term.source.trim()||!term.target.trim()||policy.terminology.length>=200} onClick={()=>{setPolicy(p=>({...p,terminology:[...p.terminology,term]}));setTerm(t=>({...t,source:'',target:''}));}}>Add term</button></div>
 {policy.terminology.map((t,i)=><p key={i}>{languages[t.sourceLanguage]}: {t.source} → {languages[t.targetLanguage]}: {t.target} <button onClick={()=>setPolicy(p=>({...p,terminology:p.terminology.filter((_,index)=>index!==i)}))}>Remove</button></p>)}<button className={field} disabled={busy} onClick={savePolicy}>Save vocabulary</button>
 <h3>Staff</h3>{staff.map(s=><div key={s.userId}><span>{s.displayName||s.userId} · {s.role} · {s.active?'Active':'Revoked'} · {s.online?'Available':'Offline'}</span><button className={field} disabled={busy||!s.active} onClick={()=>void action(async()=>{await write('/staff/'+encodeURIComponent(s.userId),{role:s.role,active:false,displayName:s.displayName,languagePairs:s.languagePairs});})}>Revoke access</button></div>)}
 <form className="space-y-2" onSubmit={e=>{e.preventDefault();void action(async()=>{await write('/staff/'+encodeURIComponent(userId),{role,active:true,displayName:name,languagePairs:pairs});setUserId('');setName('');setPairs([]);});}}>
 <label className="block">Existing Allternit account ID<input required className={field+' block'} value={userId} maxLength={128} onChange={e=>setUserId(e.target.value)}/></label><small>The person must sign in under this same organization. An ID alone does not grant organization membership.</small>
 <label className="block">Display name<input className={field+' block'} value={name} maxLength={100} onChange={e=>setName(e.target.value)}/></label><label className="block">Role<select className={field+' block'} value={role} onChange={e=>setRole(e.target.value as AgencyStaff['role'])}><option value="interpreter">Interpreter</option><option value="reviewer">Reviewer</option><option value="manager">Manager</option></select></label>
 <label className="block">Declared language directions<select multiple className={field+' block w-full'} size={6} value={pairs} onChange={e=>setPairs(Array.from(e.target.selectedOptions,o=>o.value))}>{Object.entries(languages).flatMap(([from,label])=>Object.entries(languages).filter(([to])=>to!==from).map(([to,target])=><option key={from+to} value={`${from}:${to}`}>{label} → {target}</option>))}</select></label><small>Declared directions are not certification or proof of fluency. Agency verification is separate.</small><button className={field} disabled={busy||!userId.trim()}>Save staff access</button></form>
 </>}
 </section>;
}
