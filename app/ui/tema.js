// roda antes de tudo: leva para a página do tema que este aparelho escolheu
const TEMAS=[['normal','Normal'],['mesa','Multitrack UI']],TEMA=location.pathname.startsWith('/mesa/')?'mesa':'normal';
const abreTema=t=>location.replace(t==='mesa'?'/mesa/index.html':'/');
function trocaTema(t){try{localStorage.setItem('tema',JSON.stringify(t))}catch{}abreTema(t)}
{let t=null;try{t=JSON.parse(localStorage.getItem('tema'))}catch{}if(t!==TEMA&&TEMAS.some(x=>x[0]===t))abreTema(t)}
