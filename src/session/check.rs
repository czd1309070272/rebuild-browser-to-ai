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

impl Session {
    /// What an element is right now (text, value, checked, visible, enabled, focused, valid).
    pub async fn probe(&self, id: u32) -> Result<Value> {
        let bid = self.backend(id)?;
        self.call_on(bid, PROBE_JS, json!([])).await
    }

    /// The page itself: address, title and the text a person would read.
    pub async fn page_facts(&self) -> Result<Value> {
        self.eval(
            "({url:location.href,title:document.title,text:(document.body?document.body.innerText:'').replace(/\\s+/g,' ').trim().slice(0,500000)})",
        )
        .await
    }
}
