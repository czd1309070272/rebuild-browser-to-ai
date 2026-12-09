//! Scripts injected into the page. Plain strings: nothing here talks to CDP.

pub(super) const QUIET_JS: &str = "window.__aibLast=performance.now();window.__aibMut=0;\
new MutationObserver(rs=>{window.__aibMut++;for(const r of rs)if(r.type!=='attributes'){window.__aibLast=performance.now();break}})\
.observe(document,{subtree:true,childList:true,characterData:true,attributes:true});

";

/// A short string that changes when the page does: address, number of mutations so far, scroll,
/// window size, and what the form controls hold. null while the page is still loading.
pub(super) const PROBE_JS: &str = "(()=>{if(document.readyState!=='complete')return null;\
let h=5381;for(const e of document.querySelectorAll('input,textarea,select')){\
const s=(e.type==='checkbox'||e.type==='radio')?(e.checked?'1':'0'):String(e.value);\
for(let i=0;i<s.length&&i<200;i++)h=((h<<5)+h+s.charCodeAt(i))|0;h=((h<<5)+h+7)|0}\
return [location.href,window.__aibMut||0,Math.round(scrollX),Math.round(scrollY),innerWidth,innerHeight,h].join('|')})()";

/// How a field takes a value: "text" (typed), "picker" (date/time/colour/range: set the value),
/// "file", or why it can't ("disabled", "readonly").
pub(super) const PREPARE_JS: &str = "function(){const t=(this.type||'').toLowerCase();\
if(this.disabled||this.getAttribute('aria-disabled')==='true')return 'disabled';\
if(this.getAttribute('role')==='combobox'&&(this.readOnly||!/^(INPUT|TEXTAREA)$/.test(this.tagName)&&!this.isContentEditable))return 'pick';if(this.readOnly||this.getAttribute('aria-readonly')==='true')return 'readonly';\
if(this.tagName==='INPUT'&&t==='file')return 'file';\
if(this.tagName==='INPUT'&&['date','time','datetime-local','month','week','color','range'].includes(t))return 'picker';\
if(this.tagName==='INPUT')return ['checkbox','radio','button','submit','reset','image','hidden'].includes(t)?'notext':'text';\
if(this.tagName==='TEXTAREA'||this.isContentEditable||['textbox','searchbox','combobox'].includes(this.getAttribute('role')))return 'text';\
if(this.querySelector('[contenteditable=\"\"],[contenteditable=true],textarea,input:not([type=checkbox]):not([type=radio]):not([type=button]):not([type=submit]):not([type=hidden])'))return 'text';\
return 'notext'}";

/// Select a field's whole content so typing replaces it (inputs, textareas, editable regions).
pub(super) const SELECT_ALL_JS: &str = "function(){if(this.select){try{this.select();return}catch(e){}}\
const ed=this.isContentEditable?this:this.querySelector('[contenteditable=\"\"],[contenteditable=true]');\
if(ed){ed.focus();const r=document.createRange();r.selectNodeContents(ed);\
const s=getSelection();s.removeAllRanges();s.addRange(r)}}";

/// Set a value through the native setter (frameworks see it) and fire input + change.
pub(super) const SET_VALUE_JS: &str = "function(v){const d=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value');\
d.set.call(this,v);this.dispatchEvent(new Event('input',{bubbles:true}));\
this.dispatchEvent(new Event('change',{bubbles:true}));return this.value}";

/// Milliseconds since the page last did something: a DOM change or a finished resource.
pub(super) const ACTIVITY_JS: &str = "(()=>{const now=performance.now();let last=window.__aibLast||0;\
for(const e of performance.getEntriesByType('resource'))if(e.responseEnd>last)last=e.responseEnd;\
return now-last})()";

/// Is a loading indicator showing on the first screen?
pub(super) const LOADER_JS: &str = "(()=>{const q='[aria-busy=\"true\"],[role=progressbar]:not([aria-valuenow]),img[alt*=\"loading\" i],[aria-label*=\"loading\" i],[aria-label*=\"加载\"],[class*=\"skeleton\" i],[class*=\"spinner\" i],[class*=\"loading\" i]';\
for(const e of document.querySelectorAll(q)){const r=e.getBoundingClientRect();\
if(r.width<4||r.height<4||r.bottom<0||r.top>innerHeight)continue;\
const st=getComputedStyle(e);if(st.visibility==='hidden'||st.display==='none'||+st.opacity===0)continue;\
return true}return false})()";

/// Remember what is on screen before a field is picked from, so PICK_JS only takes options that
/// the field brought up.
pub(super) const SEEN_JS: &str = "function(){if(window.__aibSeen)return;const s=new WeakSet();\
window.__aibOpen=[this,this.parentElement,this.parentElement&&this.parentElement.parentElement,this.querySelector('[role=combobox]')].some(a=>a&&a.getAttribute&&a.getAttribute('aria-expanded')==='true');\
for(const e of document.querySelectorAll('[role],[aria-selected],li,div,span,a,button,label,td,p')){const r=e.getBoundingClientRect();\
if(r.width>=2&&r.height>=2&&(!e.checkVisibility||e.checkVisibility({opacityProperty:true,visibilityProperty:true})))s.add(e)}window.__aibSeen=s}";

/// Called on a dropdown's field: find a visible option whose text matches (exact, then
/// case-insensitive). The field itself and what sits inside its box (chosen tags, the current
/// value) are not options. Prefer items of list/menu/popup containers, then the last match
/// (popups render late in the page). Returns its on-screen centre, scrolled into view.
pub(super) const PICK_JS: &str = "function(v){const norm=s=>(s||'').replace(/\\s+/g,' ').trim();const want=norm(v),lw=want.toLowerCase();\
const open=window.__aibOpen;\
let field=this;for(let k=0;k<3&&field.parentElement;k++){const b=field.parentElement.getBoundingClientRect();if(b.height>120)break;field=field.parentElement}\
const fb=field.getBoundingClientRect();\
const inField=r=>{const x=r.left+r.width/2,y=r.top+r.height/2;return x>=fb.left&&x<=fb.right&&y>=fb.top&&y<=fb.bottom};\
const vis=e=>{const r=e.getBoundingClientRect();if(r.width<2||r.height<2||inField(r))return false;const st=getComputedStyle(e);return st.visibility!=='hidden'&&+st.opacity!==0};\
const all=[...document.querySelectorAll('[role=option],[role=menuitem],[role=treeitem],[aria-selected],li,div,span,a,button,label,td,p')]\
.filter(e=>{const t=e.textContent;return t&&t.length<=want.length*3+40&&t.toLowerCase().includes(lw)})\
.filter(e=>{const seen=window.__aibSeen;if(!seen||!seen.has(e))return true;\
if(open&&e.closest('[role=option],[role=listbox],[role=menu],[role=menuitem],[role=tree],[role=treeitem],[role=grid]'))return true;\
for(let a=this,k=0;a&&k<4;a=a.parentElement,k++)for(const id of ((a.getAttribute('aria-controls')||'')+' '+(a.getAttribute('aria-owns')||'')).split(' '))\
if(id&&e.closest('#'+CSS.escape(id)))return true;return false});\
let m=all.filter(e=>norm(e.innerText)===want&&vis(e));\
if(!m.length)m=all.filter(e=>norm(e.innerText).toLowerCase()===lw&&vis(e));\
let loose=false;if(!m.length){loose=true;m=all.filter(e=>norm(e.innerText).toLowerCase().includes(lw)&&vis(e))}\
if(!m.length)return null;\
const leaf=m.filter(e=>!m.some(o=>o!==e&&e.contains(o)));\
if(loose&&leaf.length!==1)return null;\
const pref=leaf.filter(e=>e.closest('[role=option],[role=menuitem],[role=treeitem],[aria-selected],[role=listbox],[role=menu],[role=tree],[class*=option i],[class*=menu i],[class*=dropdown i],[class*=popper i],[class*=popup i],[class*=cascader i]'));\
const el=(pref.length?pref:leaf).at(-1);\
if(document.getAnimations().some(a=>a.playState==='running'&&a.effect&&a.effect.target&&a.effect.target.contains&&a.effect.target.contains(el)&&a.effect.getComputedTiming().endTime!==Infinity))return null;\
el.scrollIntoView({block:'nearest'});\
const r=el.getBoundingClientRect();return {x:r.left+r.width/2,y:r.top+r.height/2}}";

/// Called on a dropdown's field: focus the text box that filters it (the field itself or an
/// input inside it) with its text selected, so typing replaces it. False if it takes no typing.
pub(super) const TYPE_TARGET_JS: &str = "function(focus){const ok=e=>e&&/^(INPUT|TEXTAREA)$/.test(e.tagName)&&!e.readOnly&&!e.disabled&&e.type!=='hidden';\
const t=ok(this)?this:[...this.querySelectorAll('input,textarea')].find(ok)||(this.parentElement&&[...this.parentElement.querySelectorAll('input,textarea')].find(ok));\
if(!t)return false;if(focus){t.focus();if(t.select)t.select()}return true}";

/// Called on an upload element: the file input it stands for (itself, or one inside), or null.
pub(super) const FILE_INPUT_JS: &str = "function(){if(this.tagName==='INPUT'&&this.type==='file')return this;\
return this.querySelector('input[type=file]')||(this.control&&this.control.type==='file'?this.control:null)}";
