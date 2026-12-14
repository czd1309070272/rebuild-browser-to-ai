//! Facts for `export_test`: what a stable test locator for an element could be (test id, role and
//! name, placeholder, a CSS path), read from the page at the moment the element is acted on.

use super::*;

/// Run on an element. Counts are taken over the whole document so the generator knows whether a
/// locator is unique or needs `.nth()`.
const LOCATOR_JS: &str = r#"function(){
  const el=this, tag=el.tagName.toLowerCase(), type=(el.getAttribute('type')||'').toLowerCase();
  const norm=s=>(s||'').replace(/\s+/g,' ').trim();
  const roleOf=e=>{
    const r=(e.getAttribute('role')||'').split(' ')[0];
    if(['presentation','none','generic'].includes(r)) return '';
    if(r) return r;
    const t=e.tagName.toLowerCase(), ty=(e.getAttribute('type')||'text').toLowerCase();
    if(t==='a'&&e.hasAttribute('href')) return 'link';
    if(t==='button') return 'button';
    if(t==='select') return e.multiple||e.size>1?'listbox':'combobox';
    if(t==='textarea') return 'textbox';
    if(t==='img') return 'img';
    if(/^h[1-6]$/.test(t)) return 'heading';
    if(t==='input'){
      if(['button','submit','reset','image'].includes(ty)) return 'button';
      if(ty==='checkbox') return 'checkbox';
      if(ty==='radio') return 'radio';
      if(ty==='range') return 'slider';
      if(ty==='number') return 'spinbutton';
      if(['hidden','file','color','date','datetime-local','month','time','week'].includes(ty)) return '';
      return e.hasAttribute('list')?'combobox':(ty==='search'?'searchbox':'textbox');
    }
    return '';
  };
  const nameOf=e=>{
    let n=e.getAttribute('aria-label');
    if(!n&&e.getAttribute('aria-labelledby')){
      n=e.getAttribute('aria-labelledby').split(/\s+/).map(i=>{const x=document.getElementById(i);return x?x.textContent:''}).join(' ');
    }
    if(!n&&e.labels&&e.labels.length) n=Array.from(e.labels).map(l=>{
      const c=l.cloneNode(true); c.querySelectorAll('select,textarea,input,button,option').forEach(x=>x.remove()); return c.textContent;
    }).join(' ');
    const t=e.tagName.toLowerCase(), ty=(e.getAttribute('type')||'').toLowerCase();
    if(!n&&t==='input'&&['button','submit','reset'].includes(ty)) n=e.value||(ty==='submit'?'Submit':ty==='reset'?'Reset':'');
    if(!n&&t==='img') n=e.getAttribute('alt');
    if(!n&&['button','a','h1','h2','h3','h4','h5','h6'].includes(t)||(!n&&e.getAttribute('role'))) n=e.textContent;
    if(!n) n=e.getAttribute('title');
    return norm(n);
  };
  const role=roleOf(el), name=nameOf(el);
  let testid=null;
  for(const a of ['data-testid','data-test-id','data-test','data-cy']){
    const v=el.getAttribute(a);
    if(v){ testid={attr:a,value:v,count:document.querySelectorAll('['+a+'="'+CSS.escape(v).replace(/"/g,'\\"')+'"]').length}; break; }
  }
  let same={count:1,index:0};
  if(role&&name){
    const all=Array.from(document.querySelectorAll('*')).filter(e=>roleOf(e)===role&&nameOf(e).toLowerCase().includes(name.toLowerCase()));
    same={count:all.length,index:Math.max(0,all.indexOf(el))};
  }
  const id=el.id||'';
  const idCount=id?document.querySelectorAll('#'+CSS.escape(id)).length:0;
  const path=[]; let n=el;
  while(n&&n.nodeType===1&&n!==document.documentElement&&path.length<6){
    const t=n.tagName.toLowerCase();
    if(n.id&&document.querySelectorAll('#'+CSS.escape(n.id)).length===1){path.unshift('#'+CSS.escape(n.id));break;}
    const sibs=n.parentElement?Array.from(n.parentElement.children).filter(c=>c.tagName===n.tagName):[n];
    path.unshift(sibs.length>1?t+':nth-of-type('+(sibs.indexOf(n)+1)+')':t);
    n=n.parentElement;
  }
  return {tag,type,role,name:name.slice(0,80),testid,same,id,idCount,
    placeholder:el.getAttribute('placeholder')||'',
    password:type==='password',
    multiple:!!el.multiple,
    href:tag==='a'?el.getAttribute('href'):null,
    css:path.join(' > ')};
}"#;

impl Session {
    /// What a replayable locator for this element could be built from.
    pub async fn locator_facts(&self, id: u32) -> Result<Value> {
        let bid = self.backend(id)?;
        self.call_on(bid, LOCATOR_JS, json!([])).await
    }
}
