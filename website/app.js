const $=selector=>document.querySelector(selector);
const all=selector=>Array.from(document.querySelectorAll(selector));
const page=document.body.dataset.page||"overview";
let auth=null;
let perfilFundador=null;
try{const saved=sessionStorage.getItem("alpha-core-console");if(saved)auth=JSON.parse(saved)}catch{sessionStorage.removeItem("alpha-core-console")}
let base=(auth?.api||"https://api.alphacore.korczaktech.com.br").replace(/\/$/,"");
const API="https://api.alphacore.korczaktech.com.br", STORE="alpha-core-console";const esc=v=>String(v??"—").replace(/[&<>"]/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]));const n=v=>Number(v||0).toLocaleString("pt-BR");const dt=v=>v?new Date(Number(v)*1000).toLocaleString("pt-BR"):"—";
function state(t,c=""){const e=$("#connection-state");if(e)e.innerHTML='<i class="lamp '+c+'"></i>'+esc(t)}function result(id,v){const e=$(id);if(e)e.textContent=typeof v==="string"?v:JSON.stringify(v,null,2)}function b64(bytes){let s="";new Uint8Array(bytes).forEach(x=>s+=String.fromCharCode(x));return btoa(s)}function un64(s){return Uint8Array.from(atob(s.trim()),c=>c.charCodeAt(0))}function hex(b){return [...new Uint8Array(b)].map(x=>x.toString(16).padStart(2,"0")).join("")}function nonce(){return b64(crypto.getRandomValues(new Uint8Array(24))).replace(/\+/g,"-").replace(/\//g,"_").replace(/=+$/,"")}
async function importarChave(seed){const bytes=un64(seed);if(bytes.length!==32)throw Error("A semente Ed25519 deve conter 32 bytes em Base64.");const prefix=Uint8Array.from([48,46,2,1,0,48,5,6,3,43,101,112,4,34,4,32]),der=new Uint8Array(prefix.length+32);der.set(prefix);der.set(bytes,prefix.length);return crypto.subtle.importKey("pkcs8",der,{name:"Ed25519"},false,["sign"])}
function abrirBancoChaves(){return new Promise((resolve,reject)=>{const request=indexedDB.open("alpha-core-console",1);request.onupgradeneeded=()=>{if(!request.result.objectStoreNames.contains("chaves"))request.result.createObjectStore("chaves")};request.onsuccess=()=>resolve(request.result);request.onerror=()=>reject(request.error)})}
async function guardarChavePrivada(chave){const db=await abrirBancoChaves();try{await new Promise((resolve,reject)=>{const tx=db.transaction("chaves","readwrite");tx.objectStore("chaves").put(chave,"fundador");tx.oncomplete=resolve;tx.onerror=()=>reject(tx.error);tx.onabort=()=>reject(tx.error)})}finally{db.close()}}
async function carregarChavePrivada(){const db=await abrirBancoChaves();try{return await new Promise((resolve,reject)=>{const tx=db.transaction("chaves","readonly"),request=tx.objectStore("chaves").get("fundador");request.onsuccess=()=>resolve(request.result||null);request.onerror=()=>reject(request.error)})}finally{db.close()}}
async function removerChavePrivada(){const db=await abrirBancoChaves();try{await new Promise((resolve,reject)=>{const tx=db.transaction("chaves","readwrite");tx.objectStore("chaves").delete("fundador");tx.oncomplete=resolve;tx.onerror=()=>reject(tx.error)})}finally{db.close()}}
async function key(){const chave=await carregarChavePrivada();if(!chave)throw Error("Nenhuma chave privada local. Informe a semente Ed25519 ou faça a primeira ativação.");return chave}
async function validarParEd25519(seed,publica){const privada=await importarChave(seed),publicKey=await crypto.subtle.importKey("raw",un64(publica),{name:"Ed25519"},false,["verify"]),desafio=crypto.getRandomValues(new Uint8Array(32)),assinatura=await crypto.subtle.sign("Ed25519",privada,desafio);if(!await crypto.subtle.verify("Ed25519",publicKey,assinatura,desafio))throw Error("A chave pública não corresponde à semente privada.");return privada}
async function gerarParEd25519(){
 const par=await crypto.subtle.generateKey({name:"Ed25519"},true,["sign","verify"]);
 const privada= new Uint8Array(await crypto.subtle.exportKey("pkcs8",par.privateKey));
 const publica=new Uint8Array(await crypto.subtle.exportKey("raw",par.publicKey));
 if(privada.length<32)throw Error("O navegador retornou uma chave privada Ed25519 invalida.");
 return {seed:b64(privada.slice(-32)),publicKey:b64(publica)};
}
async function cifrarSementePrivada(seed,senha){
 const bytes=un64(seed);
 if(bytes.length!==32)throw Error("A semente Ed25519 deve conter 32 bytes.");
 if(senha.length<16)throw Error("A senha do cofre precisa ter ao menos 16 caracteres.");
 const salt=crypto.getRandomValues(new Uint8Array(16)),iv=crypto.getRandomValues(new Uint8Array(12));
 const material=await crypto.subtle.importKey("raw",new TextEncoder().encode(senha),"PBKDF2",false,["deriveKey"]);
 const chave=await crypto.subtle.deriveKey({name:"PBKDF2",hash:"SHA-256",salt,iterations:600000},material,{name:"AES-GCM",length:256},false,["encrypt"]);
 const cifrado=await crypto.subtle.encrypt({name:"AES-GCM",iv},chave,bytes);
 return {algoritmo:"PBKDF2-SHA-256/AES-256-GCM",salt_base64:b64(salt),nonce_base64:b64(iv),cifrado_base64:b64(cifrado),iteracoes:600000};
}
async function decifrarSementePrivada(envelope,senha){
 if(!envelope||envelope.algoritmo!=="PBKDF2-SHA-256/AES-256-GCM"||envelope.iteracoes!==600000)throw Error("O MongoDB ainda não possui uma semente privada cifrada para esta chave.");
 const material=await crypto.subtle.importKey("raw",new TextEncoder().encode(senha),"PBKDF2",false,["deriveKey"]);
 const chave=await crypto.subtle.deriveKey({name:"PBKDF2",hash:"SHA-256",salt:un64(envelope.salt_base64),iterations:envelope.iteracoes},material,{name:"AES-GCM",length:256},false,["decrypt"]);
 const bytes=await crypto.subtle.decrypt({name:"AES-GCM",iv:un64(envelope.nonce_base64)},chave,un64(envelope.cifrado_base64));
 if(bytes.byteLength!==32)throw Error("A semente privada recuperada possui tamanho inválido.");
 return b64(bytes);
}
async function carregarPerfilFundador(){
 const resposta=await fetch(base+"/api/v1/identidades/perfil-fundador",{cache:"no-store"});
 let dados={};try{dados=await resposta.json()}catch{}
 if(resposta.status===404)return null;
 if(!resposta.ok)throw Error(resposta.status+" "+(dados.codigo||"erro")+": "+(dados.mensagem||resposta.statusText));
 return dados;
}

async function signed(path,body={}){if(!auth?.token)throw Error("Console desconectado. Configure as credenciais.");const payload=JSON.stringify(body),bytes=new TextEncoder().encode(payload),time=String(Math.floor(Date.now()/1000)),nc=nonce(),th=hex(await crypto.subtle.digest("SHA-256",new TextEncoder().encode(auth.token))),bh=hex(await crypto.subtle.digest("SHA-256",bytes)),canonical=["ALPHA-CORE-REQUEST-V1","POST",path,auth.app,auth.version,auth.keyId,time,nc,th,bh].join("\n"),sig=await crypto.subtle.sign("Ed25519",await key(),new TextEncoder().encode(canonical));const r=await fetch(base+path,{method:"POST",cache:"no-store",headers:{"content-type":"application/json",authorization:"Bearer "+auth.token,"x-aplicativo":auth.app,"x-versao-aplicativo":auth.version,"x-chave-id":auth.keyId,"x-data-assinatura":time,"x-nonce":nc,"x-assinatura":b64(sig),"x-versao-assinatura":"1"},body:payload});let data;try{data=await r.json()}catch{data={}}if(!r.ok)throw Error(r.status+" "+(data.codigo||"erro")+": "+(data.mensagem||r.statusText));return data}
async function loginAssinado(body={}){const payload=JSON.stringify(body),bytes=new TextEncoder().encode(payload),time=String(Math.floor(Date.now()/1000)),nc=nonce(),th=hex(await crypto.subtle.digest("SHA-256",new Uint8Array())),bh=hex(await crypto.subtle.digest("SHA-256",bytes)),canonical=["ALPHA-CORE-REQUEST-V1","POST","/api/v1/identidades/login",auth.app,auth.version,auth.keyId,time,nc,th,bh].join("\n"),sig=await crypto.subtle.sign("Ed25519",await key(),new TextEncoder().encode(canonical));const r=await fetch(base+"/api/v1/identidades/login",{method:"POST",cache:"no-store",headers:{"content-type":"application/json","x-aplicativo":auth.app,"x-versao-aplicativo":auth.version,"x-chave-id":auth.keyId,"x-data-assinatura":time,"x-nonce":nc,"x-assinatura":b64(sig),"x-versao-assinatura":"1"},body:payload});let data;try{data=await r.json()}catch{data={}}if(!r.ok)throw Error(r.status+" "+(data.codigo||"erro")+": "+(data.mensagem||r.statusText));return data}
async function recuperarAcesso(body,credencial){const r=await fetch(base+"/api/v1/identidades/recuperar-fundador",{method:"POST",cache:"no-store",headers:{"content-type":"application/json","x-token-recuperacao":credencial,"x-aplicativo":auth.app,"x-versao-aplicativo":auth.version},body:JSON.stringify(body)});let data;try{data=await r.json()}catch{data={}}if(!r.ok)throw Error(r.status+" "+(data.codigo||"erro")+": "+(data.mensagem||r.statusText));return data}

async function pub(path){const r=await fetch(base+path,{cache:"no-store"});const d=await r.json();if(!r.ok)throw Error(r.status);return d}
function metric(a,b,c=""){return '<div class="metric"><label>'+a+'</label><strong>'+b+'</strong><small>'+c+'</small></div>'}function table(head,rows,empty="Nenhum registro retornado."){if(!rows?.length)return '<div class="empty">'+empty+'</div>';return '<div class="table-wrap"><table><thead><tr>'+head.map(x=>'<th>'+x+'</th>').join("")+'</tr></thead><tbody>'+rows.map(row=>'<tr>'+row.map(x=>'<td>'+x+'</td>').join("")+'</tr>').join("")+'</tbody></table></div>'}
function connect(){
 const e=$("#connection-form");
 e.innerHTML='<div class="section-head"><h2>Login administrativo</h2><p>Configuração carregada do registro de identidade no MongoDB.</p></div><form id="auth-form" class="panel panel-pad"><div class="form-grid"><div class="field"><label>URL da API</label><input name="api" type="url" value="'+esc(auth?.api||API)+'" required></div><div class="field"><label>Aplicativo</label><input name="app" value="'+esc(auth?.app||"alpha-admin")+'" readonly required></div><div class="field"><label>Versão cadastrada</label><input name="version" value="'+esc(auth?.version||"")+'" readonly required></div><div class="field"><label>Identificador da chave</label><input name="keyId" value="'+esc(auth?.keyId||"")+'" readonly required></div><div class="field full"><label>Semente privada Ed25519 (Base64)</label><input name="seed" type="password" autocomplete="off"><span class="help">A semente é recuperada cifrada do MongoDB e decifrada somente neste navegador.</span></div><div class="field full"><label>Senha para desbloquear a semente privada</label><input name="vaultPassword" type="password" autocomplete="current-password" required><span class="help">Esta senha não é enviada à API. Sem ela, não é possível recuperar a semente cifrada.</span></div></div><div class="form-actions"><button class="button" id="login-button" type="submit">Entrar no console</button><button class="button secondary" type="button" id="clear-auth">Desconectar e apagar chave local</button><span id="auth-msg" class="help" role="status"></span></div></form><details class="panel panel-pad" style="margin-top:16px"><summary><strong>Primeira ativação ou recuperação</strong></summary><p class="help">A recuperação grava a chave pública e a semente privada cifrada no MongoDB. Crie uma senha exclusiva de pelo menos 16 caracteres e guarde-a em um gerenciador seguro.</p><form id="recovery-form"><div class="form-grid"><div class="field full"><label>Credencial de recuperação</label><input name="credential" type="password" autocomplete="off" required></div><div class="field"><label>Novo identificador da chave</label><input name="keyId" autocomplete="off" required></div><div class="field"><label>Sujeito fundador (opcional)</label><input name="subject" autocomplete="off"></div><div class="field full"><button class="button secondary" id="generate-founder-key" type="button">Gerar nova chave Ed25519 automaticamente</button><span class="help">A chave é gerada neste navegador. A semente privada não é enviada em texto puro.</span></div><div class="field full"><label>Chave pública Ed25519 (Base64)</label><input name="publicKey" autocomplete="off" required readonly></div><div class="field full"><label>Semente privada Ed25519 (Base64, 32 bytes)</label><input name="seed" type="password" autocomplete="off" required readonly></div><div class="field full"><label>Nova senha do cofre (mínimo 16 caracteres)</label><input name="vaultPassword" type="password" autocomplete="new-password" minlength="16" required></div></div><div class="form-actions"><button class="button" id="recovery-button" type="submit">Recuperar e salvar no MongoDB</button><span id="recovery-msg" class="help" role="status"></span></div></form></details><div class="notice" style="margin-top:12px">A semente é cifrada no navegador com PBKDF2-SHA-256 e AES-256-GCM antes de ser enviada. O MongoDB armazena somente o envelope cifrado; a senha e a semente em texto puro não são enviadas nem armazenadas no servidor.</div>';
 const authForm=$("#auth-form");
 const recoveryForm=$("#recovery-form");
 const preencherPerfil=perfil=>{
  if(!perfil)return;
  if(perfil.url_api_publica){
   authForm.elements.namedItem("api").value=perfil.url_api_publica;
   base=perfil.url_api_publica.replace(/\/$/,"");
  }
  authForm.elements.namedItem("app").value=perfil.aplicativo;
  authForm.elements.namedItem("version").value=perfil.versao_aplicativo;
  authForm.elements.namedItem("keyId").value=perfil.identificador_chave;
 };
 const obterPerfil=async()=>{
  base=authForm.elements.namedItem("api").value.trim().replace(/\/$/,"");
  const perfil=await carregarPerfilFundador();
  if(perfil){perfilFundador=perfil;preencherPerfil(perfil);}
  return perfil;
 };
 obterPerfil().then(perfil=>{
  const message=$("#auth-msg");
  if(perfil){
   message.textContent=perfil.semente_privada_cifrada?"Perfil, versão, chave e envelope cifrado carregados do MongoDB.":"Chave encontrada no MongoDB, mas ainda sem semente privada cifrada. Faça a recuperação para cadastrá-la.";
  }else{
   message.textContent="Perfil de fundador não encontrado. Faça a primeira ativação/recuperação.";
  }
 }).catch(error=>{$("#auth-msg").textContent="Não foi possível carregar o perfil do MongoDB: "+error.message;});
 authForm.onsubmit=async event=>{
  event.preventDefault();
  const form=event.currentTarget,button=$("#login-button"),message=$("#auth-msg");
  const candidate=Object.fromEntries(new FormData(form));
  candidate.api=candidate.api.trim().replace(/\/$/,"");
  const seedInformada=(candidate.seed||"").trim(),senha=candidate.vaultPassword||"";
  delete candidate.seed;delete candidate.vaultPassword;
  const previousAuth=auth,previousBase=base;
  auth=candidate;base=candidate.api;
  button.disabled=true;message.textContent="Carregando perfil e desbloqueando chave do MongoDB...";
  try{
   const perfil=await obterPerfil();
   if(!perfil)throw Error("O registro do fundador não foi encontrado no MongoDB.");
   candidate.api=perfil.url_api_publica||candidate.api;
   candidate.app=perfil.aplicativo;candidate.version=perfil.versao_aplicativo;candidate.keyId=perfil.identificador_chave;
   base=candidate.api.replace(/\/$/,"");
   auth=candidate;
   let seed=seedInformada,envelopeNovo=null;
   if(!seed){
    if(!perfil.semente_privada_cifrada)throw Error("Não existe semente privada cifrada no MongoDB. Informe a semente ou execute a recuperação.");
    seed=await decifrarSementePrivada(perfil.semente_privada_cifrada,senha);
   }else{
    if(senha.length<16)throw Error("Para salvar a semente no MongoDB, use uma senha exclusiva de ao menos 16 caracteres.");
    envelopeNovo=await cifrarSementePrivada(seed,senha);
   }
   const privada=await validarParEd25519(seed,perfil.chave_publica);
   await guardarChavePrivada(privada);
   const data=await loginAssinado({});
   auth={...candidate,token:data.jwt_administrativo};
   if(envelopeNovo)await signed("/api/v1/privado/identidades/semente",envelopeNovo);
   sessionStorage.setItem(STORE,JSON.stringify(auth));
   form.elements.namedItem("seed").value="";
   form.elements.namedItem("vaultPassword").value="";
   message.textContent=(envelopeNovo?"Semente cifrada e salva no MongoDB. ":"")+"Login concluído. Sessão válida até "+new Date(data.expira_em_unix*1000).toLocaleString("pt-BR")+".";
   state("Fundador autenticado","ok");
   if(page==="overview")loadOverview();
   if(page==="telemetry")loadTelemetry();
   if(page==="governance")loadGovernance();
  }catch(error){
   auth=previousAuth;base=previousBase;
   message.textContent="Falha no login: "+error.message;
   state("Falha na autenticação","fail");
  }finally{button.disabled=false}
 };
 const gerarChaveButton=$("#generate-founder-key");
 gerarChaveButton.onclick=async()=>{
  const original=gerarChaveButton.textContent;
  gerarChaveButton.disabled=true;gerarChaveButton.textContent="Gerando par Ed25519...";
  try{
   const par=await gerarParEd25519();
   recoveryForm.elements.namedItem("publicKey").value=par.publicKey;
   recoveryForm.elements.namedItem("seed").value=par.seed;
   if(!recoveryForm.elements.namedItem("keyId").value.trim())recoveryForm.elements.namedItem("keyId").value="admin-"+crypto.randomUUID();
   $("#recovery-msg").textContent="Nova chave gerada localmente. Informe a credencial de recuperação e a senha do cofre para gravar o envelope cifrado no MongoDB.";
  }catch(error){$("#recovery-msg").textContent="Falha ao gerar chave: "+error.message;}
  finally{gerarChaveButton.disabled=false;gerarChaveButton.textContent=original;}
 };
 recoveryForm.onsubmit=async event=>{
  event.preventDefault();
  const form=event.currentTarget,button=$("#recovery-button"),message=$("#recovery-msg");
  const recovery=Object.fromEntries(new FormData(form));
  const api=authForm.elements.namedItem("api").value.trim().replace(/\/$/,"");
  const previousAuth=auth,previousBase=base;
  button.disabled=true;message.textContent="Validando o par e cifrando a semente no navegador...";
  try{
   base=api;
   const perfil=await carregarPerfilFundador();
   const apiFinal=perfil?.url_api_publica||api;
   base=apiFinal;
   authForm.elements.namedItem("api").value=apiFinal;
   const app=perfil?.aplicativo||"alpha-admin";
   const version=perfil?.versao_aplicativo||authForm.elements.namedItem("version").value.trim()||"1.0.0";
   const keyId=recovery.keyId.trim();
   const seed=recovery.seed.trim();
   const senha=recovery.vaultPassword;
   if(senha.length<16)throw Error("A senha do cofre precisa ter ao menos 16 caracteres.");
   const privada=await validarParEd25519(seed,recovery.publicKey.trim());
   const envelope=await cifrarSementePrivada(seed,senha);
   const candidate={api:apiFinal,app,version,keyId};
   auth=candidate;
   const pedido={identificador_chave:keyId,chave_publica:recovery.publicKey.trim(),envelope_semente_privada:envelope};
   if(recovery.subject.trim())pedido.sujeito_fundador=recovery.subject.trim();
   const data=await recuperarAcesso(pedido,recovery.credential.trim());
   await guardarChavePrivada(privada);
   auth={...candidate,token:data.jwt_administrativo};
   sessionStorage.setItem(STORE,JSON.stringify(auth));
   authForm.elements.namedItem("app").value=app;
   authForm.elements.namedItem("version").value=version;
   authForm.elements.namedItem("keyId").value=keyId;
   authForm.elements.namedItem("seed").value="";
   authForm.elements.namedItem("vaultPassword").value="";
   form.reset();
   perfilFundador=await carregarPerfilFundador();
   message.textContent="Semente privada cifrada e chave pública salvas no MongoDB. Sessão administrativa criada.";
   state("Fundador autenticado","ok");
   if(page==="overview")loadOverview();
   if(page==="telemetry")loadTelemetry();
   if(page==="governance")loadGovernance();
  }catch(error){
   auth=previousAuth;base=previousBase;
   message.textContent="Falha na recuperação: "+error.message;
   state("Recuperação recusada","fail");
  }finally{button.disabled=false}
 };
 $("#clear-auth").onclick=async()=>{
  sessionStorage.removeItem(STORE);auth=null;base=API;
  await removerChavePrivada().catch(()=>{});
  connect();state("Desconectado");
 };
}
function overview(){return '<header class="page-head"><div><div class="eyebrow">Supervisão / estado geral</div><h1>Alpha Core</h1><p>Saúde do núcleo, tráfego agregado e estado declarado dos aplicativos K-HUB.</p></div><div class="updated" id="updated">Aguardando consulta</div></header><div id="metrics" class="metrics">'+metric("Serviço","—","/saude")+metric("MongoDB","—","Conectividade privada")+metric("Aplicativos com sinal","—","Heartbeat válido por 180 s")+metric("Requisições","—","Último resumo")+'</div><section class="section split"><div class="panel"><div class="panel-pad section-head"><h2>Aplicativos observados</h2><p>Heartbeat declarado pelo cliente</p></div><div id="apps"><div class="empty">Aguardando autenticação.</div></div></div><div class="panel panel-pad"><h2>Último resumo</h2><div id="summary" class="empty">Sem dados carregados.</div></div></section><section class="section"><div class="notice"><strong>Limite de observabilidade.</strong> O estado é declarado pelo aplicativo. Ausência de heartbeat não prova falha do processo cliente.</div></section><section class="section"><div class="section-head"><h2>Componentes do núcleo</h2></div><div class="endpoint-list"><div class="endpoint"><b class="method">01</b><div><code>Gateway</code><small>JWT, assinatura, versão, permissões e limites.</small></div></div><div class="endpoint"><b class="method">02</b><div><code>Event Router</code><small>Inscrições e entregas por destinatário.</small></div></div><div class="endpoint"><b class="method">03</b><div><code>Delta Sync</code><small>Deltas leves, cursor e idempotência.</small></div></div><div class="endpoint"><b class="method">04</b><div><code>Identidades</code><small>Chaves, revogação e proteção contra replay.</small></div></div></div></section>'}
function gateway(){return '<header class="page-head"><div><div class="eyebrow">Módulo 01 / entrada</div><h1>Gateway e segurança</h1><p>Validação de identidade, versão, assinatura, permissões e limites antes de encaminhar requisições.</p></div></header><div class="metrics">'+metric("Assinatura","Ed25519","Protocolo V1")+metric("Hash","SHA-256","Token e corpo")+metric("Corpo máximo","1 MiB","Requisição protegida")+metric("Nonce","Distribuído","MongoDB + TTL")+'</div><section class="section"><div class="section-head"><h2>Verificação de acesso</h2><p>POST /api/v1/gateway/verificar</p></div><div class="panel panel-pad"><p class="help">Requer permissão gateway:acessar.</p><button class="button" id="check-gateway">Validar credenciais</button><pre class="result" id="gateway-result">Aguardando execução.</pre></div></section><section class="section"><div class="section-head"><h2>Ordem de validação</h2></div><div class="panel">'+table(["Etapa","Controle","Comportamento"],[["01","Tamanho e JSON","Rejeita corpo malformado ou acima do limite."],["02","Aplicativo e versão","Versão não permitida recebe HTTP 426."],["03","JWT e permissões","Valida emissor, audiência, expiração e escopo."],["04","Assinatura Ed25519","Hash SHA-256 do token e do corpo."],["05","Replay","Nonce único persistido com validade."],["06","Rate limit","Limites por IP e conta."]])+'</div></section><section class="section"><div class="notice">Os limitadores por IP e conta são locais à instância. Não representam uma quota global distribuída entre múltiplas instâncias.</div></section>'}
function events(){return '<header class="page-head"><div><div class="eyebrow">Módulo 02 / barramento</div><h1>Roteador de eventos</h1><p>Publicação, distribuição e confirmação de entregas entre aplicativos inscritos no K-HUB.</p></div></header><div class="metrics">'+metric("Coleção","eventos","Entregas persistidas")+metric("Inscrições","inscricoes_eventos","Tipos por aplicativo")+metric("Entrega","Por destinatário","Uma entrega por app inscrito")+metric("Falhas","Retentativa","Nova tentativa agendada")+'</div><section class="section"><div class="section-head"><h2>Rotas disponíveis</h2><p>Protegidas pelo Gateway</p></div><div class="panel panel-pad"><div class="endpoint-list"><div class="endpoint"><b class="method">POST</b><div><code>/api/v1/eventos/inscricoes</code><small>Substitui os tipos inscritos.</small></div></div><div class="endpoint"><b class="method">POST</b><div><code>/api/v1/eventos</code><small>Publica evento e cria entregas.</small></div></div><div class="endpoint"><b class="method">POST</b><div><code>/api/v1/eventos/receber</code><small>Retira entregas do app e sujeito autenticados.</small></div></div><div class="endpoint"><b class="method">POST</b><div><code>/api/v1/eventos/{id}/confirmar</code><small>Confirma uma entrega.</small></div></div><div class="endpoint"><b class="method">POST</b><div><code>/api/v1/eventos/{id}/falhar</code><small>Registra falha e agenda nova tentativa.</small></div></div></div></div></section><section class="section"><div class="notice"><strong>Limite da API atual.</strong> Não existe endpoint administrativo para leitura global da fila. Por isolamento, o console não simula nem consulta entregas em nome de contas clientes. A atividade agregada está na página Telemetria.</div></section>'}
function sync(){return '<header class="page-head"><div><div class="eyebrow">Módulo 03 / sincronização</div><h1>Delta Sync</h1><p>Distribuição incremental de alterações pequenas. Arquivos completos não são armazenados nem distribuídos pelo Alpha Core.</p></div></header><div class="metrics">'+metric("Coleção","deltas","Alterações imutáveis")+metric("Payload máximo","24 KiB","Dados serializados")+metric("Página máxima","100","Deltas por consulta")+metric("Validade padrão","30 dias","Configurável")+'</div><section class="section"><div class="section-head"><h2>Rotas disponíveis</h2></div><div class="panel panel-pad"><div class="endpoint-list"><div class="endpoint"><b class="method">POST</b><div><code>/api/v1/sincronizacao/inscricoes</code><small>Define os recursos acompanhados.</small></div></div><div class="endpoint"><b class="method">POST</b><div><code>/api/v1/sincronizacao/deltas</code><small>Publica uma alteração idempotente.</small></div></div><div class="endpoint"><b class="method">POST</b><div><code>/api/v1/sincronizacao/consultar</code><small>Consulta alterações após o cursor.</small></div></div></div></div></section><section class="section"><div class="section-head"><h2>Contrato de paginação</h2></div><div class="panel panel-pad"><pre class="result">{ "cursor": null, "limite": 50 }</pre><p class="help">A resposta contém deltas, cursor_anterior, proximo_cursor e mais_dados. O cliente só deve persistir o próximo cursor depois de aplicar a página com sucesso.</p></div></section><section class="section"><div class="notice">O isolamento considera aplicativo destinatário, sujeito autenticado e recurso. O cursor é mantido pelo cliente; perder o cursor exige reconstrução a partir da fonte de dados do aplicativo.</div></section>'}
function telemetry(){return '<header class="page-head"><div><div class="eyebrow">Módulo 04 / métricas</div><h1>Telemetria e governança</h1><p>Resumos agregados do Gateway. Corpos, tokens, assinaturas, IPs e identificadores de conta não são persistidos pela telemetria.</p></div><div id="updated" class="updated">Aguardando consulta</div></header><div id="metrics" class="metrics">'+metric("Requisições","—","Último intervalo")+metric("RPS médio","—","Por intervalo")+metric("Bloqueios","—","Requisições recusadas")+metric("Latência média","—","Milissegundos")+'</div><section class="section"><div class="section-head"><h2>Atividade por aplicativo e versão</h2></div><div class="panel" id="telemetry-apps"><div class="empty">Aguardando autenticação.</div></div></section><section class="section split"><div class="panel panel-pad"><h2>Distribuição de latência</h2><div id="latency" class="empty">Sem dados.</div></div><div class="panel panel-pad"><h2>Respostas HTTP</h2><div id="http" class="empty">Sem dados.</div></div></section><section class="section"><div class="section-head"><h2>Tráfego por rota</h2><p>Rotas normalizadas</p></div><div class="panel" id="routes"><div class="empty">Sem dados.</div></div></section><section class="section"><div class="section-head"><h2>Contas por plano</h2><p>Claim opcional do JWT</p></div><div class="panel" id="plans"><div class="empty">Sem dados.</div></div></section><section class="section"><div class="section-head"><h2>Auditoria agregada</h2></div><div class="panel" id="audit"><div class="empty">Sem dados.</div></div><button class="button" id="refresh" style="margin-top:12px">Atualizar</button></section>'}
function identity(){return '<header class="page-head"><div><div class="eyebrow">Módulo 05 / confiança</div><h1>Cofre de identidade</h1><p>Inventário de chaves públicas, rotação, revogação de chaves e invalidação de tokens JWT.</p></div></header><div class="metrics">'+metric("Assinatura","Ed25519","Por app e instalação")+metric("Nonces","SHA-256","Unicidade distribuída")+metric("Tokens","JTI","Revogação com TTL")+metric("PQC","Preparação","ML-DSA-65 não ativo")+'</div><section class="section"><div class="section-head"><h2>Consultar inventário de chaves</h2><p>identidade:gerenciar</p></div><div class="panel panel-pad"><div class="field"><label>Aplicativo</label><input id="identity-app" value="acta"></div><button class="button" id="load-keys" style="margin-top:12px">Consultar</button><div id="keys" class="result">Nenhuma consulta executada.</div></div></section><section class="section"><div class="section-head"><h2>Registrar chave pública</h2></div><form id="register" class="panel panel-pad"><div class="form-grid"><div class="field"><label>Aplicativo</label><input name="aplicativo" required></div><div class="field"><label>Identificador da instalação</label><input name="identificador" required></div><div class="field full"><label>Sujeito fundador (obrigatório para alpha-admin)</label><input name="sujeito"></div><div class="field full"><label>Chave pública Ed25519 (Base64, 32 bytes)</label><input name="chave_publica" required></div></div><button class="button" style="margin-top:12px">Registrar chave</button></form></section><section class="section"><div class="section-head"><h2>Revogar chave</h2></div><form id="revoke-key" class="panel panel-pad"><div class="form-grid"><div class="field"><label>Aplicativo</label><input name="aplicativo" required></div><div class="field"><label>Identificador</label><input name="identificador" required></div><div class="field full"><label>Motivo</label><input name="motivo" maxlength="240" required></div></div><button class="button danger" style="margin-top:12px">Revogar chave</button></form></section><section class="section"><div class="section-head"><h2>Revogar token</h2></div><form id="revoke-token" class="panel panel-pad"><div class="field"><label>Identificador JWT (jti)</label><input name="identificador_token" minlength="16" required></div><button class="button danger" style="margin-top:12px">Revogar token</button></form></section><pre id="identity-result" class="result">Operações exigem assinatura e permissão administrativa específica.</pre><div class="notice">ML-DSA-65 está documentado como algoritmo futuro. Não está implementado nem habilitado; o perfil atual usa Ed25519 e SHA-256.</div>'}
function governance(){return '<header class="page-head"><div><div class="eyebrow">Módulo 06 / controle</div><h1>Governança do núcleo</h1><p>Políticas centrais, versões autorizadas, controles criptográficos e estado agregado do cofre de identidades.</p></div><div class="updated" id="governance-updated">Aguardando consulta</div></header><div id="governance-metrics" class="metrics">'+metric("Fundadores ativos","—")+metric("Chaves ativas","—")+metric("Sessões ativas","—")+metric("Registros de auditoria","—")+'</div><section class="section"><div class="section-head"><h2>Políticas centrais</h2></div><div class="panel" id="governance-policy"><div class="empty">Aguardando autenticação.</div></div></section><section class="section"><div class="section-head"><h2>Aplicativos e versões autorizadas</h2></div><div class="panel" id="governance-apps"><div class="empty">Sem dados.</div></div></section><section class="section"><div class="section-head"><h2>Origens CORS autorizadas</h2></div><div class="panel" id="governance-origins"><div class="empty">Sem dados.</div></div></section><section class="section"><div class="section-head"><h2>Estado do cofre MongoDB</h2></div><div class="panel" id="governance-identities"><div class="empty">Sem dados.</div></div><button class="button" id="refresh-governance" style="margin-top:12px">Atualizar governança</button></section><div class="notice">A consulta é somente leitura. Segredos, sementes privadas, URI de conexão e JWT bruto não são retornados por este endpoint.</div>'}
const render={overview,gateway,events,sync,telemetry,identity,governance};$("#workspace").innerHTML=(render[page]||overview)();all(".nav a").forEach(a=>a.classList.toggle("active",a.dataset.page===page));connect();
async function run(path,body,target){try{const d=await signed(path,body);result(target,d);state("Operação concluída","ok");return d}catch(e){result(target,e.message);state("Consulta recusada","fail")}}
async function loadOverview(){try{const [health,privateHealth,rows]=await Promise.all([pub("/saude"),signed("/api/v1/privado/telemetria/saude"),signed("/api/v1/privado/telemetria/resumo",{limite:1})]);const latest=rows[0],apps=privateHealth.aplicativos||[];$("#metrics").innerHTML=metric("Serviço",'<span class="status good">'+esc(health.estado)+'</span>',"Versão "+esc(health.versao))+metric("MongoDB",'<span class="status '+(privateHealth.mongodb==="operacional"?"good":"bad")+'">'+esc(privateHealth.mongodb)+'</span>')+metric("Apps com sinal",n(apps.filter(a=>a.estado!=="sem_sinal").length),apps.length+" cadastrados")+metric("Requisições",n(latest?.requisicoes),dt(latest?.gerado_em));$("#apps").innerHTML=table(["Aplicativo","Versão","Estado","Último sinal"],apps.map(a=>[esc(a.aplicativo),esc(a.versao||"—"),'<span class="status '+(a.estado==="operacional"?"good":a.estado==="degradado"?"warn":"bad")+'">'+esc(a.estado)+'</span>',dt(a.ultimo_sinal)]));$("#summary").innerHTML=latest?'<div class="metric"><label>RPS médio</label><strong>'+Number(latest.requisicoes_por_segundo||0).toFixed(3)+'</strong><small>Latência '+Number(latest.latencia_media_ms||0).toFixed(2)+' ms</small></div><p class="help">Aceitas '+n(latest.aceitas)+' · Bloqueadas '+n(latest.bloqueadas)+' · Erros '+n(latest.erros_servidor)+'</p>':"Nenhum resumo.";$("#updated").textContent="Atualizado "+new Date().toLocaleString("pt-BR");state("API e telemetria acessíveis","ok")}catch(e){state("Falha na consulta privada","fail");$("#summary").textContent=e.message}}
async function loadTelemetry(){try{const [rows,audit]=await Promise.all([signed("/api/v1/privado/telemetria/resumo",{limite:60}),signed("/api/v1/privado/telemetria/auditoria",{limite:60})]);const x=rows[0];$("#metrics").innerHTML=metric("Requisições",n(x?.requisicoes),"Último intervalo")+metric("RPS médio",Number(x?.requisicoes_por_segundo||0).toFixed(3))+metric("Bloqueios",n(x?.bloqueadas),n(x?.versoes_bloqueadas)+" por versão")+metric("Latência média",Number(x?.latencia_media_ms||0).toFixed(2)+" ms","Máxima "+n(x?.latencia_maxima_ms)+" ms")+metric("Contas ativas",n(x?.contas_ativas),"Sujeitos únicos no intervalo")+metric("Erros internos",n(x?.erros_servidor),"Respostas 5xx");$("#telemetry-apps").innerHTML=table(["Aplicativo","Versão","Requisições","Aceitas","Bloqueadas"],(x?.aplicativos||[]).sort((a,b)=>b.requisicoes-a.requisicoes).map(a=>[esc(a.aplicativo),esc(a.versao),n(a.requisicoes),n(a.aceitas),n(a.bloqueadas)]));const bs=x?.latencia_buckets||[],max=Math.max(1,...bs.map(b=>b.total));$("#latency").innerHTML='<div class="bars">'+bs.map(b=>'<div class="bar-row"><span>'+esc(b.faixa)+'</span><div class="bar-track"><div class="bar-fill" style="width:'+(b.total/max*100)+'%"></div></div><b>'+n(b.total)+'</b></div>').join("")+'</div>';$("#http").innerHTML=table(["Status","Total"],(x?.status_http||[]).map(s=>[esc(s.status),n(s.total)]));$("#audit").innerHTML=table(["Motivo","Aplicativo","Versão","HTTP","Total"],audit.map(a=>[esc(a.motivo),esc(a.aplicativo),esc(a.versao),esc(a.status),n(a.total)]));$("#routes").innerHTML=table(["Rota","Requisições","Aceitas","Bloqueadas","Latência média"],(x?.rotas||[]).sort((a,b)=>b.requisicoes-a.requisicoes).map(r=>[esc(r.rota),n(r.requisicoes),n(r.aceitas),n(r.bloqueadas),Number(r.latencia_media_ms||0).toFixed(2)+" ms"]));$("#plans").innerHTML=table(["Plano","Contas observadas"],(x?.planos||[]).map(p=>[esc(p.plano),n(p.contas)]));$("#updated").textContent=rows.length+" intervalos · "+new Date().toLocaleString("pt-BR");state("Telemetria atualizada","ok")}catch(e){state("Falha na telemetria","fail");$("#audit").textContent=e.message}}
async function loadGovernance(){try{const d=await signed("/api/v1/privado/governanca/configuracao",{}),i=d.identidades||{};$("#governance-metrics").innerHTML=metric("Fundadores ativos",n(i.fundadores_ativos),"Registro central")+metric("Chaves ativas",n(i.chaves_ativas),"Ed25519")+metric("Sessões ativas",n(i.sessoes_ativas),"JWT com hash no MongoDB")+metric("Auditoria",n(i.registros_auditoria),"Registros persistidos");$("#governance-policy").innerHTML=table(["Política","Valor"],[["Serviço",esc(d.servico)+" · "+esc(d.versao)],["Banco MongoDB",esc(d.banco_dados)],["Aplicativo administrativo",esc(d.aplicativo_administrativo)],["Emissor / audiência",esc(d.emissor_token)+" / "+esc(d.audiencia_token)],["Chave pública do servidor",esc(d.identificador_chave_servidor)],["JWT",esc(d.algoritmo_jwt)],["Assinatura de requisição",esc(d.algoritmo_assinatura)],["Hash",esc(d.algoritmo_hash)],["Segredo JWT",esc(d.armazenamento_segredo_jwt)],["Sessões",esc(d.armazenamento_sessoes)],["Nonces",esc(d.armazenamento_nonces)],["Limite por IP",n(d.limite_por_ip)],["Limite por chave/conta",n(d.limite_por_conta)],["Janela de limite",n(d.janela_limite_segundos)+" s"],["Corpo máximo",n(d.tamanho_maximo_corpo)+" bytes"],["Tolerância de assinatura",n(d.tolerancia_assinatura_segundos)+" s"],["Assinatura legada",d.aceitar_assinatura_legada?"Ativa":"Desativada"],["IP encaminhado confiável",d.confiar_ip_encaminhado?"Sim":"Não"],["Intervalo de telemetria",n(d.intervalo_telemetria_segundos)+" s"],["Retenção de telemetria",n(d.retencao_telemetria_dias)+" dias"],["PQC",esc(d.pqc)]]);$("#governance-apps").innerHTML=table(["Aplicativo","Versões permitidas"],(d.aplicativos||[]).map(a=>[esc(a.aplicativo),esc((a.versoes||[]).join(", "))]));$("#governance-origins").innerHTML=table(["Origem autorizada"],(d.origens_permitidas||[]).map(o=>[esc(o)]));$("#governance-identities").innerHTML=table(["Indicador","Quantidade"],[["Credenciais de recuperação disponíveis",n(i.recuperacoes_disponiveis)],["Tokens revogados",n(i.tokens_revogados)],["Nonces ativos",n(i.nonces_ativos)],["Registros de auditoria",n(i.registros_auditoria)]]);$("#governance-updated").textContent="Atualizado "+new Date().toLocaleString("pt-BR");state("Governança atualizada","ok")}catch(e){state("Falha na governança","fail");$("#governance-policy").textContent=e.message}}
if(page==="telemetry")$("#refresh").onclick=loadTelemetry;
if(page==="governance")$("#refresh-governance").onclick=loadGovernance;if(page==="gateway")$("#check-gateway").onclick=()=>run("/api/v1/gateway/verificar",{},"#gateway-result");
if(page==="identity"){$("#load-keys").onclick=async()=>{const d=await run("/api/v1/privado/identidades/chaves/consultar",{aplicativo:$("#identity-app").value.trim()},"#identity-result");if(Array.isArray(d))$("#keys").innerHTML=table(["Aplicativo","Identificador","Sujeito","Estado","Criada em","Motivo"],d.map(k=>[esc(k.aplicativo),esc(k.identificador),esc(k.sujeito||"—"),esc(k.estado),dt(k.criada_em),esc(k.motivo_revogacao||"—")]))};for(const [id,path] of [["register","/api/v1/privado/identidades/chaves/registrar"],["revoke-key","/api/v1/privado/identidades/chaves/revogar"],["revoke-token","/api/v1/privado/identidades/tokens/revogar"]])$("#"+id).onsubmit=e=>{e.preventDefault();const body=Object.fromEntries(new FormData(e.currentTarget));if(!body.sujeito)delete body.sujeito;run(path,body,"#identity-result")}}
if(auth){
 (async()=>{try{
  if(auth.seed){
   const seedLegada=auth.seed;delete auth.seed;
   await guardarChavePrivada(await importarChave(seedLegada));
   sessionStorage.setItem(STORE,JSON.stringify(auth));
  }
  await signed("/api/v1/privado/telemetria/saude",{});
  state("Fundador autenticado","ok");
  if(page==="overview")loadOverview();
  if(page==="telemetry")loadTelemetry();
  if(page==="governance")loadGovernance();
 }catch(error){state("Sessão inválida — faça login novamente","fail");}})();
}else state("Desconectado");
