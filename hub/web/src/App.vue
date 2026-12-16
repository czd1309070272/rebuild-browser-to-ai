<script setup lang="ts">
import { ref, computed, onUnmounted } from 'vue'
import {ElButton, ElDialog, ElInput, ElSelect, ElOption, ElMessage, ElMessageBox} from 'element-plus'
type Gateway={id:string,label:string,online:boolean,seen:string|null}
type Device={id:string,label:string,online:boolean,gateway:string}
type Grant={actor:string,device:string,expires:string,draft:boolean}
const draft=ref(false)
type Overview={space:string,role:string,gateways:Gateway[],devices:Device[],agents:string[],grants:Grant[],events:{created:string,actor:string,action:string,target:string}[]}
const token=ref(''), snapshot=ref<Overview>(), filter=ref(''), section=ref('设备'), actor=ref(''), device=ref(''), secret=ref(''), title=ref(''), selected=ref(''), busy=ref(false)
const groups=computed(()=>snapshot.value?.gateways.filter(g=>!selected.value||selected.value===g.id)||[])
const rows=computed(()=>snapshot.value?.devices.filter(d=>(!selected.value||d.gateway===selected.value)&&(d.label+' '+d.id).toLowerCase().includes(filter.value.toLowerCase()))||[])
const active=computed(()=>snapshot.value?.devices.filter(d=>d.online).length||0)
const time=(s:string|null)=>s?new Date(s).toLocaleString('zh-CN',{hour12:false}):'尚未连接'
const labels:Record<string,string>={invite:'签发注册码',agent:'创建 Agent',grant:'授予访问',grant_draft:'授权模拟填表',revoke:'撤销访问',register:'网关接入',disconnect:'注销网关'}
let timer:number|undefined, epoch=0
function logout(){
  epoch++; clearInterval(timer);timer=undefined;snapshot.value=undefined;token.value='';title.value='';secret.value='';selected.value='';section.value='设备';actor.value='';device.value='';filter.value=''
}
async function call(data?:Record<string,string>){
  const r=await fetch(data?'/api/manage':'/api/overview',{method:data?'POST':'GET',headers:{Authorization:'Bearer '+token.value,'Content-Type':'application/json'},body:data?JSON.stringify(data):undefined,cache:'no-store'})
  if(!r.ok)throw Error(r.status===403||r.status===401?'凭证无效或权限不足':r.status===409?'名称已存在':'操作未完成，请检查连接和输入')
  return r.json()
}
async function refresh(){
  const version=++epoch
  try {
    const result=await call()
    if(epoch!==version)return
    snapshot.value=result
    if(!timer)timer=window.setInterval(refresh,10000)
  }catch(e){if(epoch===version){ElMessage.error((e as Error).message);logout();timer=undefined}}
}
onUnmounted(logout)
async function manage(op:string,who='',target=''){
  if(op==='disconnect'||op==='revoke'){
    try{await ElMessageBox.confirm('确认'+labels[op]+'？对应访问权限将立即失效。','确认操作',{confirmButtonText:'确认',cancelButtonText:'取消'})}catch{return}
  }
  busy.value=true
  try{
    const data=await call({op,actor:who,device:target})
    if(data.token){secret.value=data.token;title.value=op==='invite'?'网关注册码 · 10 分钟内有效':'Agent 凭证 · 24 小时内有效'}
    else {title.value='';ElMessage.success('操作完成')}
    await refresh()
  }catch(e){ElMessage.error((e as Error).message)}
  finally{busy.value=false}
}
function dialog(label:string,id=''){draft.value=false;actor.value='';device.value=id;secret.value='';title.value=label}
</script>

<template>
<div v-if="!snapshot" class="login">
  <div class="brand"><i></i>AIB <span>Hub</span></div>
  <h1>进入管理台</h1><p>使用工作区凭证查看获授权的设备。</p>
  <el-input size="large" type="password" autocomplete="off" v-model="token" placeholder="工作区凭证" @keyup.enter="refresh"/>
  <el-button size="large" type="primary" :disabled="!token" @click="refresh">进入工作区</el-button>
</div>
<div class="layout" v-else>
<aside>
  <div class="brand"><i></i>AIB <span>Hub</span></div>
  <small>工作区</small><strong>{{snapshot.space}}</strong>
  <nav><button v-for="name in snapshot.role==='admin'?['设备','授权','审计']:['设备']" :key="name" :class="{current:name===section}" @click="section=name">{{name}}</button></nav>
  <template v-if="snapshot.role==='admin'">
    <small>网关 · {{snapshot.gateways.length}}</small>
    <button :class="{current:!selected && section==='设备'}" @click="selected=''; section='设备'">全部网关</button>
    <button v-for="g in snapshot.gateways" :key="g.id" @click="selected=g.id;section='设备'" :class="{current:selected===g.id}"><b :class="{on:g.online}"></b>{{g.label}}</button>
  </template>
  <footer><button @click="logout()">退出工作区</button></footer>
</aside>
<main>
  <header><div><small>AIB HUB / {{snapshot.space}}</small><h1>{{section==='设备'?'设备总览':section==='授权'?'访问授权':'操作审计'}}</h1></div>
    <div><el-button @click="refresh">刷新</el-button>
    <el-button v-if="snapshot.role==='admin'&&section==='设备'" type="primary" :loading="busy" @click="manage('invite')">＋ 接入网关</el-button>
    <el-button v-if="section==='授权'" type="primary" @click="dialog('创建 Agent')">＋ 创建 Agent</el-button></div>
  </header>
  <template v-if="section==='设备'">
    <div class="stats"><div v-for="[label,value] in [['可见设备',snapshot.devices.length],['在线设备',active],['不可达',snapshot.devices.length-active]]" :key="label"><small>{{label}}</small><h2>{{value}}</h2></div></div>
    <div class="tools"><h3>共享设备</h3><el-input style="width:255px" clearable v-model="filter" placeholder="搜索设备名称或 ID"/></div>
    <section v-for="g in groups" :key="g.id">
      <div class="heading"><strong><b :class="{on:g.online}"></b>{{g.label}}</strong><span>{{g.online?'在线':'网关不可达'}} · {{time(g.seen)}}</span>
      <el-button link type="danger" @click="manage('disconnect','',g.id)">注销网关</el-button></div>
      <div class="row" v-for="d in rows.filter(d=>d.gateway===g.id)" :key="d.id"><strong>{{d.label}}</strong><code :title="d.id">{{d.id.slice(0,14)}}</code><span :class="{good:d.online}">{{d.online?'在线':g.online?'节点离线':'网关不可达'}}</span><el-button text @click="dialog('授权一小时',d.id)">授权</el-button></div>
      <p v-if="!rows.some(d=>d.gateway===g.id)">{{filter?'未找到匹配设备':'网关尚未共享设备'}}</p>
    </section>
    <p v-if="!groups.length&&snapshot.role==='admin'">先生成注册码，在 AIB 网关完成接入。</p>
    <section v-if="snapshot.role==='agent'"><div v-for="d in rows" :key="d.id" class="row"><strong>{{d.label}}</strong><code>{{d.id}}</code><span>{{d.online?'在线':'不可达'}}</span></div><p v-if="!rows.length">暂无获授权的设备</p></section>
  </template>
  <section v-else-if="section==='授权'"><div class="heading">当前授权 · {{snapshot.grants.length}}</div>
    <div v-for="g in snapshot.grants" :key="g.actor+g.device" class="row"><strong>{{g.actor}}</strong><span>{{snapshot.devices.find(d=>d.id===g.device)?.label}}</span><span>{{g.draft?'含模拟填表':'浏览测试页'}}</span><span>{{time(g.expires)}} 到期</span><el-button link type="danger" @click="manage('revoke',g.actor,g.device)">撤销</el-button></div>
    <p v-if="!snapshot.grants.length">从设备列表选择一台设备，为 Agent 授权。</p>
  </section>
  <section v-else><div class="heading">最近 50 条记录</div><div v-for="(e,i) in snapshot.events" :key="i" class="row"><span>{{time(e.created)}}</span><strong>{{e.actor}}</strong><span>{{labels[e.action]||e.action}}</span><code>{{e.target}}</code></div></section>
</main>
<el-dialog :model-value="!!title" :title="title" width="460px" @close="title='';secret=''">
  <template v-if="secret"><p>仅显示一次，请妥善保存。</p><code class="secret">{{secret}}</code></template>
  <template v-else-if="device"><p>仅允许在此设备访问内置测试页面。</p><el-select v-model="actor" placeholder="选择 Agent"><el-option v-for="a in snapshot.agents" :key="a" :label="a" :value="a"/></el-select><p><label><input type="checkbox" v-model="draft"> 允许填写离线表单及模拟员工选择（最多 263 人）</label></p></template>
  <el-input v-else v-model="actor" placeholder="Agent 名称（英文、数字、横线、下划线）"/>
  <template #footer><el-button @click="title='';secret=''">关闭</el-button><el-button v-if="!secret" :disabled="!actor" :loading="busy" type="primary" @click="manage(device?(draft?'grant_draft':'grant'):'agent',actor,device)">确认</el-button></template>
</el-dialog>
</div>
</template>
