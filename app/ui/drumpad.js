// drum pad: presets com até 10 grupos de 9 pads. A mesma tela serve aos dois temas; o som sai do computador.
const DPCOR=['#e5484d','#f76b15','#ffb224','#d9cf2e','#7bc74d','#2fb66a','#12bcd4','#4b9be0','#6e7bff','#b13fe0','#e24bbb','#9aa5ab'],DPN=9,DPG=10;
const DPTECLA={7:0,8:1,9:2,4:3,5:4,6:5,1:6,2:7,3:8};
let dp=null,dpG=memo.le('dpGrupo',0),dpEd=false,dpAlvo=null,dpBotoes=[],dpBusca=0;const dpFila={},dpPreso=new Set();
const dpEl=novo('section',{id:'dp',className:TEMA,hidden:true});dpEl.setAttribute('aria-label','Drum pad');document.body.append(dpEl);
const dpBt=(t,f,cl='')=>novo('button',{textContent:t,onclick:f,className:cl});
const dpTopo={volta:dpBt('‹ Voltar',()=>dpFecha()),toca:dpBt('Tocar',()=>$('#play').click(),'dpToca'),preset:dpBt('',()=>dpPresets(),'dpNome'),vol:novo('input',{type:'range',min:0,max:1,step:.01}),cala:dpBt('Parar sons',()=>{dpPreso.clear();tenta(()=>dpManda('dp_cala',{}))}),edita:dpBt('Editar',()=>{dpEd=!dpEd;dpPinta()})};
const dpNav=novo('nav',{className:'dpGrupos'}),dpGrade=novo('div',{className:'dpGrade'});dpNav.setAttribute('aria-label','Grupos');
{const v=dpTopo.vol;v.setAttribute('aria-label','Volume do drum pad');let t;v.oninput=()=>{clearTimeout(t);t=setTimeout(()=>dpManda('dp_vol',{vol:+v.value}).catch(()=>{}),30)};v.onchange=()=>{clearTimeout(t);tenta(()=>invoke('dp_vol',{vol:+v.value,fim:true}))};
 dpEl.append(novo('header',{},dpTopo.volta,dpTopo.toca,dpTopo.preset,novo('label',{className:'dpVol'},novo('span',{textContent:'Volume'}),v),dpTopo.cala,dpTopo.edita),dpNav,dpGrade)}
// o toque não entra na fila dos outros comandos: esperar uma resposta atrasaria a batida
const dpManda=(c,v)=>PC?window.__TAURI__.core.invoke('api',{c,v}):manda(c,v,4000);
const dpPreset=()=>dp.presets[dp.usa],dpGrupo=()=>dpPreset().grupos[dpG];
function dpBate(k,dedo){const p=dpGrupo().pads[k],n=dpG*DPN+k,b=dpBotoes[k];
  if(!p.som){if(dedo)aviso('Pad vazio. Toque em Editar e depois nele para pôr um som.');return}
  if(dedo){dpPreso.add(n);b.classList.add('on');clearTimeout(b.t)}else{if(!dpPreso.delete(n))return;b.t=setTimeout(()=>b.classList.remove('on'),90);if(p.modo!==2)return}
  // pela rede, soltar não pode chegar antes de apertar
  const vai=()=>dpManda('dp_bate',{n,dedo}).catch(e=>aviso(e?.message||String(e)));dpFila[n]=dedo?vai():(dpFila[n]||Promise.resolve()).then(vai)}
const dpSolta=()=>{for(const n of[...dpPreso])if(Math.floor(n/DPN)===dpG)dpBate(n%DPN,false);dpPreso.clear()};
for(let k=0;k<DPN;k++){const b=novo('button',{className:'dpPad'+(k<3?' fino':'')},novo('i'),novo('b'),novo('small'));dpBotoes.push(b);dpGrade.append(b);
  b.onpointerdown=e=>{if(e.button)return;e.preventDefault();if(dpEd)return;try{b.setPointerCapture(e.pointerId)}catch{}dpBate(k,true)};b.onpointerup=b.onpointercancel=()=>dpEd||dpBate(k,false);b.onclick=()=>dpEd&&dpPad(k);b.oncontextmenu=e=>e.preventDefault();
  b.onkeydown=e=>{if(!dpEd&&(e.key==='Enter')&&!e.repeat){e.preventDefault();dpBate(k,true);dpBate(k,false)}}}
const DPMODO=['','Repete','Segura'];
function dpPinta(){if(!dp)return;const pr=dpPreset();dpG=Math.min(dpG,pr.grupos.length-1);dpEl.classList.toggle('ed',dpEd);dpTopo.preset.textContent=pr.nome+' ▾';dpTopo.edita.textContent=dpEd?'Pronto':'Editar';dpTopo.edita.setAttribute('aria-pressed',dpEd);if(document.activeElement!==dpTopo.vol)dpTopo.vol.value=dp.vol;
  dpNav.replaceChildren(...pr.grupos.map((g,i)=>{const b=dpBt(g.nome,()=>{if(i===dpG)return dpEd&&dpGrupoMuda();dpSolta();dpG=i;memo.poe('dpGrupo',i);dpPinta()});b.dataset.g=i;b.setAttribute('aria-pressed',i===dpG);if(dpEd&&i===dpG)b.append(novo('small',{textContent:'mudar'}));return b}),...(dpEd&&pr.grupos.length<DPG?[dpBt('+ Grupo',()=>dpSalva(t=>{t.presets[t.usa].grupos.push({nome:'Grupo '+(pr.grupos.length+1),pads:[]});return()=>dpVai(pr.grupos.length)}),'mais')]:[]));
  dpGrupo().pads.forEach((p,k)=>{const b=dpBotoes[k];b.style.setProperty('--c',DPCOR[p.cor]);b.classList.toggle('vazio',!p.som);b.children[1].textContent=p.nome||(p.som?'Pad '+(k+1):dpEd?'+':'');b.children[2].textContent=p.som?DPMODO[p.modo]:dpEd?'Pôr um som':'';b.setAttribute('aria-label',(p.nome||'Pad '+(k+1))+(p.som?'':', vazio'))});dpLuz()}
const dpVai=i=>{dpG=i;memo.poe('dpGrupo',i);dpPinta()};
// quem está repetindo fica aceso, também nas outras telas
const dpToca=n=>!!(est.batendo?.[n>>5]>>>(n&31)&1);
function dpLuz(){dpBotoes.forEach((b,k)=>b.classList.toggle('toca',dpToca(dpG*DPN+k)));for(const b of dpNav.children)if(b.dataset.g)b.classList.toggle('toca',Array.from({length:DPN},(_,k)=>dpToca(b.dataset.g*DPN+k)).some(Boolean));dpTopo.toca.textContent=est.tocando?'Pausar':'Tocar';dpTopo.toca.disabled=$('#play').disabled}
let dpErroN='';
function dpEstado(){const algum=!!est.batendo?.some(x=>x);document.querySelectorAll('.dpAbre').forEach(b=>b.classList.toggle('dpAceso',algum));if(est.nuvem&&est.nuvem!==dpErroN)aviso('Biblioteca: '+est.nuvem,9000);dpErroN=est.nuvem||'';if(dpEl.hidden)return;dpLuz();
  if(dp&&est.dpV!==dp.versao&&!dpBusca&&!$('#dlg').open)dpCarrega()}
async function dpCarrega(){const v=++dpBusca;try{const t=await invoke('dp');if(v===dpBusca)dp=t}finally{if(v===dpBusca)dpBusca=0}dpPinta()}
async function dpAbre(){if(rasc)return aviso('Termine a edição antes');if(await tenta(async()=>{await dpCarrega();return true})){dpEd=false;dpEl.hidden=false;document.body.classList.add('comDp');dpPinta()}}
function dpFecha(){dpSolta();dpEl.hidden=true;document.body.classList.remove('comDp');if(est.batendo?.some(x=>x))avisoAcao('Ainda tem pad repetindo','Parar sons',()=>tenta(()=>dpManda('dp_cala',{})))}
// muda uma cópia e manda inteira; se outra tela mudou antes, busca de novo em vez de passar por cima
async function dpSalva(mexe){const t=structuredClone(dp),depois=mexe(t);try{dp=await invoke('dp_salva',{v:t});if(typeof depois==='function')depois();dpPinta();return true}catch(e){aviso(e?.message||String(e),7000);await dpCarrega().catch(()=>{});return false}}
const dpMexe=(k,o)=>dpSalva(t=>{Object.assign(t.presets[t.usa].grupos[dpG].pads[k],o)});

// ---------- editar
const dpNomeia=(titulo,valor,n,f,extra=()=>[])=>{const i=novo('input',{type:'text',value:valor,maxLength:n});i.setAttribute('aria-label','Nome');caixa(titulo,d=>d.append(novo('h3',{textContent:'Nome'}),i,...extra()),'Salvar',()=>i.value.trim()?f(i.value.trim()):(aviso('Dê um nome'),false))};
function dpGrupoMuda(){const l=dpPreset().grupos,g=dpG,faz=(f,i)=>async()=>{if(await dpSalva(t=>{f(t.presets[t.usa].grupos)})){dpVai(i);$('#dlg').close()}};
  dpNomeia('Grupo',l[g].nome,16,n=>dpSalva(t=>{t.presets[t.usa].grupos[g].nome=n}),()=>[novo('div',{className:'botoes'},...(g?[dpBt('← Antes',faz(v=>v.splice(g-1,0,v.splice(g,1)[0]),g-1))]:[]),...(g<l.length-1?[dpBt('Depois →',faz(v=>v.splice(g+1,0,v.splice(g,1)[0]),g+1))]:[]),...(l.length<DPG?[dpBt('Duplicar',faz(v=>v.splice(g+1,0,structuredClone(v[g])),g+1))]:[]),...(l.length>1?[dpBt('Apagar grupo',faz(v=>v.splice(g,1),Math.max(0,g-1)),'apagar')]:[])),novo('p',{className:'nota',textContent:`Até ${DPG} grupos por preset, com ${DPN} pads cada.`})])}
function dpPresets(){caixa('Presets',d=>{const l=novo('div',{className:'lista'});dp.presets.forEach((p,i)=>{const b=dpBt(p.nome,async()=>{if(i===dp.usa||await dpSalva(t=>{t.usa=i;return()=>dpVai(0)}))$('#dlg').close()});b.append(novo('small',{textContent:p.grupos.length===1?'1 grupo':p.grupos.length+' grupos'}));b.setAttribute('aria-pressed',i===dp.usa);l.append(b)});
    const novoP=p=>dpSalva(t=>{t.presets.push(p);t.usa=t.presets.length-1;return()=>dpVai(0)});
    d.append(l,novo('div',{className:'botoes'},dpBt('+ Novo',()=>dpNomeia('Preset novo','',30,n=>novoP({nome:n,grupos:[]})),'ciano'),dpBt('Renomear',()=>dpNomeia('Nome do preset',dpPreset().nome,30,n=>dpSalva(t=>{t.presets[t.usa].nome=n}))),dpBt('Duplicar',async()=>{if(await novoP({...structuredClone(dpPreset()),nome:(dpPreset().nome.slice(0,24)+' cópia')}))$('#dlg').close()}),...(dp.presets.length>1?[dpBt('Apagar este',()=>caixa(`Apagar "${dpPreset().nome}"?`,d=>d.append(novo('p',{textContent:'O preset sai com todos os grupos e pads. Não dá para desfazer.'}),novo('div',{className:'botoes'},dpBt('Apagar',async()=>{if(await dpSalva(t=>{t.presets.splice(t.usa,1);t.usa=0;return()=>dpVai(0)}))$('#dlg').close()},'apagar'))),'Manter'),'apagar')]:[])))},'Fechar')}
let dpCopiado=null;
function dpPad(k){const p=()=>dpGrupo().pads[k],desliza=(r,min,max,passo,nome)=>{const i=novo('input',{type:'range',min,max,step:passo,value:p()[r]});i.setAttribute('aria-label',nome);i.onchange=()=>dpMexe(k,{[r]:+i.value});return i},liga=(r,t,s)=>{const i=novo('input',{type:'checkbox',checked:p()[r],onchange:()=>dpMexe(k,{[r]:i.checked})});return novo('label',{},i,novo('span',{},t,novo('span',{textContent:s})))};
  const i=novo('input',{type:'text',value:p().nome,maxLength:24,placeholder:'Ex.: Bumbo'}),arq=novo('input',{type:'file',accept:'audio/*,.wav,.mp3,.m4a,.aac,.flac,.ogg,.aif,.aiff',multiple:true,hidden:true}),cores=novo('div',{className:'dpCores'}),diz=novo('p',{className:'nota'});i.setAttribute('aria-label','Nome do pad');i.onchange=()=>dpMexe(k,{nome:i.value});diz.setAttribute('role','status');
  DPCOR.forEach((c,n)=>{const b=novo('button',{onclick:async()=>{if(await dpMexe(k,{cor:n}))[...cores.children].forEach((x,j)=>x.setAttribute('aria-pressed',j===n))}});b.style.background=c;b.setAttribute('aria-label','Cor '+(n+1));b.setAttribute('aria-pressed',n===p().cor);cores.append(b)});
  dpAlvo={preset:dp.usa,grupo:dpG,pad:k};arq.onchange=async()=>{const fs=[...arq.files].slice(0,DPN-k);arq.value='';let foi=0;for(const[n,f]of fs.entries()){diz.textContent=`Enviando ${f.name}...`;try{dp=await dpEnvia(f,k+n);foi++}catch(e){diz.textContent=`${f.name}: ${e?.message||e}`;dpPinta();return}}if(foi){dpPinta();if(diz.isConnected)dpPad(k)}};
  caixa('Pad '+(k+1),d=>{const som=!!p().som;d.append(novo('h3',{textContent:'Som'}),novo('div',{className:'botoes'},...(som?[dpBt('▶ Ouvir',()=>{dpManda('dp_bate',{n:dpG*DPN+k,dedo:true}).catch(e=>aviso(String(e)));if(p().modo===2)setTimeout(()=>dpManda('dp_bate',{n:dpG*DPN+k,dedo:false}).catch(()=>{}),1500)},'ciano')]:[]),...(PC?[]:[dpBt('Enviar deste aparelho',()=>arq.click(),som?'':'ciano')]),dpBt(PC?som?'Trocar o som':'Escolher o som':'Escolher no computador',()=>explora('pad'),som||!PC?'':'ciano'),...(som?[dpBt('Tirar o som',async()=>{if(await dpMexe(k,{som:'',nome:''}))dpPad(k)},'apagar')]:[])),arq,diz);
    if(!som)d.append(novo('p',{className:'nota',textContent:'Pode escolher vários áudios de uma vez: eles enchem este pad e os seguintes. Até 60 segundos cada.'}));
    d.append(novo('h3',{textContent:'Nome'}),i,novo('h3',{textContent:'Cor'}),cores,novo('h3',{textContent:'Ao tocar'}));escolha(d,[[0,'Uma vez'],[1,'Repete'],[2,'Só enquanto segura']],p().modo,v=>dpMexe(k,{modo:v}));
    d.append(novo('h3',{textContent:'Volume'}),desliza('vol',0,1,.01,'Volume do pad'),novo('h3',{textContent:'Lado'}),desliza('lado',-1,1,.1,'Lado do som'),liga('corta','Cala os outros pads do grupo','Ex.: o chimbal fechado corta o aberto.'),liga('fones','Só nos fones','Sai junto do click, quando as saídas estão separadas.'),
      novo('div',{className:'botoes'},...(som?[dpBt('Copiar pad',()=>{dpCopiado=structuredClone(p());aviso('Pad copiado. Abra outro pad e toque em Colar.')})]:[]),...(dpCopiado?[dpBt('Colar aqui',async()=>{if(await dpMexe(k,dpCopiado))dpPad(k)})]:[])))},'Pronto',async()=>i.value!==p().nome?dpMexe(k,{nome:i.value}):true)}
async function dpEnvia(f,pad){if(f.size>40*1048576)throw'Passa de 40 MB';const r=await fetch('/api/dp_envia',{method:'POST',headers:{'x-eu':EU,'x-nome':encodeURIComponent(f.name),'x-onde':`${dpAlvo.preset}-${dpAlvo.grupo}-${pad}`},body:f}).catch(()=>{throw'O envio parou no meio. Tente de novo.'});if(!r.ok)throw await r.text();return r.json()}
// chamado pelo explorador de arquivos
async function dpPoe(caminhos){dp=await invoke('dp_som',{...dpAlvo,caminhos});dpPinta();dpPad(dpAlvo.pad)}

// ---------- teclado: 1 a 9 no desenho do teclado numérico; setas trocam o grupo; Esc sai
addEventListener('keydown',e=>{if(dpEl.hidden||$('#dlg').open||document.querySelector('dialog[open]')||e.ctrlKey||e.altKey||e.metaKey)return;const k=DPTECLA[e.key];if(e.key==='Tab'||e.key==='Enter'||e.target===dpTopo.vol&&/^Arrow/.test(e.key))return;e.stopImmediatePropagation();
  if(e.code==='Space'){e.preventDefault();if(!e.repeat)$('#play').click()}else if(e.repeat)return;else if(e.key==='Escape')dpFecha();else if(e.key==='ArrowLeft'||e.key==='ArrowRight'){const n=dpG+(e.key==='ArrowLeft'?-1:1);if(dpPreset().grupos[n]){dpSolta();dpVai(n)}}else if(k!=null&&!dpEd)dpBate(k,true)},true);
addEventListener('keyup',e=>{const k=DPTECLA[e.key];if(!dpEl.hidden&&k!=null&&dpPreso.has(dpG*DPN+k))dpBate(k,false)},true);
addEventListener('blur',dpSolta);document.addEventListener('visibilitychange',()=>document.hidden&&dpSolta());

// ---------- por onde se entra
{const ICO='<svg viewBox="0 0 24 24" class="traco"><path d="M4 4h4v2H4zM10 4h4v2h-4zM16 4h4v2h-4zM4 9h4v5H4zM10 9h4v5h-4zM16 9h4v5h-4zM4 16h4v5H4zM10 16h4v5h-4zM16 16h4v5h-4z"/></svg>';
 if(TEMA==='mesa'){const e=tecla('DRUM PAD',dpAbre,'dpAbre');e.style.gridColumn='1/-1';$('#vistas').append(e);const b=novo('button',{className:'esc opcEd dpAbre dpMetal',onclick:dpAbre});b.innerHTML=ICO;b.setAttribute('aria-label','Drum pad');$('.metal [data-v=Rep]').before(b)}
 else{$('.baixo .abas').append(dpBt('Drum pad',dpAbre,'dpAbre'));const b=novo('button',{className:'dpAbre',onclick:dpAbre});b.innerHTML=ICO+'<small>Drum pad</small>';$('#atalhos').append(b)}}
