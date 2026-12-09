//! Facts for the `check` tool: what an element or the page is right now, read straight from the
//! page so an assertion never depends on a picture.

use super::*;

/// Run on an element: its text, value, state. Passwords report only that there is one.
const PROBE_JS: &str = r#"function(){
  const el=this, tag=el.tagName.toLowerCase(), type=(el.type||'').toLowerCase();
  const norm=s=>(s||'').replace(/\s+/g,' ').trim();
  const cs=getComputedStyle(el), r=el.getBoundingClientRect();
  let value=null, shown=null;
  if(tag==='input'||tag==='textarea'||tag==='select') value=String(el.value);
  else if(el.isContentEditable) value=el.innerText;
  if(tag==='select') shown=Array.from(el.selectedOptions).map(o=>norm(o.text)).join(' | ');
  if(type==='password') value='\u0000password:'+value.length;
  let checked=null;
  if(tag==='input'&&(type==='checkbox'||type==='radio')) checked=el.checked;
  else if(el.hasAttribute('aria-checked')) checked=el.getAttribute('aria-checked')==='true';
  let text=norm(el.innerText||el.textContent);
  if(!text) text=norm(el.getAttribute('aria-label')||el.title||'');
  let valid=null, message='';
  if(typeof el.checkValidity==='function'&&(tag==='input'||tag==='textarea'||tag==='select')){valid=el.checkValidity();message=el.validationMessage||'';}
  return {tag,type,text:text.slice(0,2000),value,shown,checked,valid,message,
    visible:el.isConnected&&r.width>0&&r.height>0&&cs.visibility!=='hidden'&&cs.display!=='none'&&parseFloat(cs.opacity)>0,
    enabled:!(el.matches(':disabled')||el.getAttribute('aria-disabled')==='true'),
    focused:document.activeElement===el};
}"#;

/// Run on an element: everything that decides whether a click reaches it.
const DIAG_JS: &str = r#"function(){
  const el=this, cs=getComputedStyle(el), r=el.getBoundingClientRect();
  const vw=innerWidth, vh=innerHeight;
  const norm=s=>(s||'').replace(/\s+/g,' ').trim();
  const desc=e=>{ if(!e) return 'nothing';
    let s=e.tagName.toLowerCase(); if(e.id) s+='#'+e.id;
    const c=(typeof e.className==='string'?e.className:'').trim().split(/\s+/).filter(Boolean).slice(0,2);
    if(c.length) s+='.'+c.join('.');
    const t=norm(e.innerText||e.getAttribute('aria-label')||'').slice(0,40);
    return t? s+' "'+t+'"' : s; };
  // disabled by itself or by a disabled fieldset
  let disabled=el.matches(':disabled')||el.getAttribute('aria-disabled')==='true';
  let disabledBy=null;
  if(disabled){ const fs=el.closest('fieldset:disabled'); if(fs&&fs!==el) disabledBy=desc(fs); }
  // an ancestor that turns pointer events off (the element itself too)
  let noPointer=null;
  for(let a=el;a&&a!==document.documentElement;a=a.parentElement){ if(getComputedStyle(a).pointerEvents==='none'){ noPointer=desc(a); break; } }
  // hidden by itself or an ancestor
  let hidden=null;
  for(let a=el;a&&a!==document.documentElement;a=a.parentElement){ const s=getComputedStyle(a);
    if(s.display==='none'){hidden=desc(a)+' has display:none';break;}
    if(s.visibility==='hidden'&&a===el){hidden='visibility:hidden';break;}
    if(parseFloat(s.opacity)===0){hidden=desc(a)+' has opacity:0';break;} }
  const cx=Math.min(Math.max(r.left+r.width/2,0),vw-1), cy=Math.min(Math.max(r.top+r.height/2,0),vh-1);
  const sized=r.width>0&&r.height>0;
  const inView=r.right>0&&r.bottom>0&&r.left<vw&&r.top<vh;
  let covered=null;
  if(sized&&inView){
    // look through shadow roots: elementFromPoint stops at the outermost host (<ui-button>)
    let top=document.elementFromPoint(cx,cy);
    for(let i=0;top&&top.shadowRoot&&i<10;i++){const inner=top.shadowRoot.elementFromPoint(cx,cy);if(!inner||inner===top)break;top=inner;}
    // containment that also climbs out of shadow trees
    const within=(a,b)=>{for(let n=b,i=0;n&&i<200;n=n.parentNode||n.host,i++){if(n===a)return true}return false};
    const lab=top&&top.closest&&top.closest('label');
    const fine=!top||top===el||within(el,top)||within(top,el)||(lab&&lab.control===el);
    if(!fine) covered=desc(top);
  }
  return {what:desc(el),tag:el.tagName.toLowerCase(),rect:[Math.round(r.left),Math.round(r.top),Math.round(r.width),Math.round(r.height)],
    viewport:[vw,vh],sized,inView,disabled,disabledBy,noPointer,hidden,covered,
    style:{display:cs.display,visibility:cs.visibility,opacity:cs.opacity,pointerEvents:cs.pointerEvents,position:cs.position,zIndex:cs.zIndex},
    point:[Math.round(cx),Math.round(cy)]};
}"#;

impl Session {
    /// What an element is right now (text, value, checked, visible, enabled, focused, valid).
    pub async fn probe(&self, id: u32) -> Result<Value> {
        let bid = self.backend(id)?;
        self.call_on(bid, PROBE_JS, json!([])).await
    }

    /// Why a click on this element might not do what is expected: its box, the styles that decide
    /// whether it takes clicks, whether it is disabled, and what is on top of it. The page is
    /// scrolled to the element first, as a click would.
    pub async fn diagnose(&self, id: u32) -> Result<Value> {
        let bid = self.backend(id)?;
        let _ = self.cdp().send("DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": bid}), self.s()).await;
        self.call_on(bid, DIAG_JS, json!([])).await
    }

    /// The page itself: address, title and the text a person would read.
    pub async fn page_facts(&self) -> Result<Value> {
        self.eval(
            "({url:location.href,title:document.title,text:(document.body?document.body.innerText:'').replace(/\\s+/g,' ').trim().slice(0,500000)})",
        )
        .await
    }
}
