'use strict';
const $ = id => document.getElementById(id);
const modal = $('modal');
const esc = value => String(value ?? '').replace(/[<>&"']/g, ch =>
  ({'<':'&lt;', '>':'&gt;', '&':'&amp;', '"':'&quot;', "'":'&#39;'})[ch]);
const format = new Intl.NumberFormat('ru');
const idOf = m => m?.permamenturl || m?.modid;
const paths = {
  home:'M3 10 12 3l9 7v10a1 1 0 0 1-1 1h-5v-7H9v7H4a1 1 0 0 1-1-1Z',
  catalog:'M2 12a10 10 0 1 0 20 0 10 10 0 1 0-20 0M16.5 7.5l-3 6-6 3 3-6Z',
  packs:'M2 7 12 2l10 5-10 5ZM2 12l10 5 10-5M2 17l10 5 10-5',
  settings:'M3 6h4m5 0h9M3 17h10m5 0h3M7 6a2.5 2.5 0 1 0 5 0 2.5 2.5 0 1 0-5 0m6 11a2.5 2.5 0 1 0 5 0 2.5 2.5 0 1 0-5 0',
  user:'M4 21v-2a5 5 0 0 1 5-5h6a5 5 0 0 1 5 5v2M8 7a4 4 0 1 0 8 0 4 4 0 1 0-8 0',
  refresh:'M21 4v6h-6M3 20v-6h6m12-4A9.2 9.2 0 0 0 4 7m-1 7a9.2 9.2 0 0 0 17 3',
  search:'M3 10.5a7.5 7.5 0 1 0 15 0 7.5 7.5 0 1 0-15 0M16 16l5 5',
  play:'M6 4.4a1.1 1.1 0 0 1 1.68-.93l12 7.6a1.1 1.1 0 0 1 0 1.86l-12 7.6A1.1 1.1 0 0 1 6 19.6Z',
  plus:'M12 4v16M4 12h16', x:'M6 6l12 12M18 6 6 18', right:'m9 6 6 6-6 6', left:'m15 6-6 6 6 6',
  download:'M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4',
  export:'M12 16V3m-5 5 5-5 5 5M4 16v4h16v-4',
  folder:'M2 19V5a1 1 0 0 1 1-1h6l3 3h9a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1ZM2 10h20',
  clock:'M2 12a10 10 0 1 0 20 0 10 10 0 1 0-20 0M12 6v6l4 2',
  game:'M6 6h12q2 0 3 4l1 7q0 4-4 1l-3-3H9l-3 3q-4 3-4-1l1-7q1-4 3-4ZM6 11h4m-2-2v4m7-1h.2m2-2h.2',
  edit:'m14 5 5 5M4 16 17 3q1-1 2 0l2 2q1 1 0 2L8 20l-5 1Z',
  trash:'M3 6h18M9 6V3h6v3m4 0-1 15H6L5 6m5 4v7m4-7v7',
  check:'m4 12 5 5L20 6',photo:'M3 4h18v16H3ZM3 17l6-6 4 4 3-3 5 5M14 8h.1',
  link:'M13 4h7v7M20 4 10 14M9 5H5v14h14v-4',
  cube:'m3 7 9-5 9 5v10l-9 5-9-5ZM3 7l9 5 9-5m-9 5v10',
};
function icon(key, size=18) {
  return '<svg aria-hidden="true" class="'+(key==='spin'?'spin':'')+'" width="'+size+'" height="'+size+'" viewBox="0 0 24 24" fill="'+(key==='play'?'currentColor':'none')+'" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="'+paths[key==='spin'?'refresh':key]+'"/></svg>';
}

// Data and operations live in Rust. Only one foreground operation is allowed at a time.
let state = {packs:[], errors:[], catalog:[]};
let route='home', selected='', page=1, filter='all', tag='', gameVersion='', order='popular';
let refreshing=false, offline=false, busy=false, loginPending=false, seq=0, timer;
const pending = new Map();
const labels = {
  game:'Выберите папку игры', image:'Выберите изображение', import:'Импорт модпака',
  export:'Экспорт модпака', login:'Вход в аккаунт', run:'Подготовка модпака',
  local:'Добавление файлов', download:'Загрузка сборки', inspect:'Проверка игры'
};
function loading(on, text='') {
  busy=on;
  $('progress').hidden=!on;
  document.querySelector('aside').inert=on;
  document.querySelector('main').inert=on;
  modal.querySelectorAll('button,input,select,textarea').forEach(el=>el.inert=on);
  if (on) {
    const box=$('progress');
    (modal.open ? modal : document.body).append(box);
    box.innerHTML=icon('spin')+'<span>'+esc(text)+'</span>';
  }
}
function call(cmd, fields={}, quiet=false) {
  return new Promise((resolve,reject)=>{
    if (busy && !quiet) return reject(new Error('Подождите завершения операции.'));
    const id=++seq;
    pending.set(id,{resolve,reject,quiet});
    if (!quiet) loading(true,labels[cmd] || 'Сохранение…');
    try { window.ipc.postMessage(JSON.stringify({id,cmd,...fields})); }
    catch (e) { window.receive({id,error:e.message}); }
  });
}
window.receive=({id,data,error,progress})=>{
  const r=pending.get(id);
  if (!r) return;
  if (typeof progress==='string') {
    if (!r.quiet) loading(true,progress);
    return;
  }
  pending.delete(id);
  if (!r.quiet) loading(false);
  if (error) r.reject(new Error(error));
  else r.resolve(data);
};
function notify(text, error=false) {
  const box=$('notice');
  (modal.open ? modal : document.body).append(box);
  box.textContent=text;
  box.hidden=false;
  box.className=error?'error':'';
  clearTimeout(timer);
  timer=setTimeout(()=>{box.hidden=true;},error?9000:3500);
}
function report(e) { notify(e.message||String(e),true); }
$('notice').onclick=()=>$('notice').hidden=true;
function close() {
  if (busy) return;
  $('notice').hidden=true;
  document.body.append($('notice'),$('progress'));
  modal.close();
  modal.innerHTML='';
  dialogActions.clear();
}
modal.addEventListener('cancel',event=>{
  event.preventDefault();
  if (loginPending) cancelLogin().catch(report);
  else close();
});
modal.addEventListener('click',event=>{
  if (event.target!==modal||loginPending||busy) return;
  const b=modal.getBoundingClientRect();
  if (event.clientX<b.left||event.clientX>b.right||event.clientY<b.top||event.clientY>b.bottom) close();
});

// Keep modal bindings separate so a background catalog update cannot reset an open form.
let buildingModal=false, contentStart=0;
const pageActions=new Map(), dialogActions=new Map();
function bind(fn, event='click') {
  const map=buildingModal?dialogActions:pageActions;
  const key=String(map.size);
  map.set(key,fn);
  return ' data-'+event+'="'+key+'"';
}
for (const type of ['click','change','submit']) {
  document.addEventListener(type,async event=>{
    const el=event.target.closest('[data-'+type+']');
    if (!el) return;
    if (type==='submit') event.preventDefault();
    if (busy) return;
    const map=modal.contains(el)?dialogActions:pageActions;
    try { await map.get(el.dataset[type])?.(el); }
    catch(e){report(e);}
  });
}
function button(label, fn, glyph='', cls='', disabled=false) {
  return '<button type="button" class="'+cls+'"'+bind(fn)+(disabled?' disabled':'')+'>'+(glyph?icon(glyph):'')+esc(label)+'</button>';
}
function mini(label,fn,glyph,cls='ghost',disabled=false) {
  return '<button type="button" title="'+esc(label)+'" aria-label="'+esc(label)+'" class="icon '+cls+'"'+bind(fn)+(disabled?' disabled':'')+'>'+icon(glyph)+'</button>';
}
function dialog(title,body,wide=false) {
  close();
  buildingModal=true;
  try {
    modal.className=wide?'wide':'';
    modal.innerHTML='<div class="row"><h2 id="dialogTitle">'+esc(title)+'</h2>'+
      (loginPending?'':mini('Закрыть',close,'x'))+'</div>'+body();
    modal.showModal();
    modal.scrollTop=0;
    modal.querySelector('[autofocus]')?.focus();
  } finally { buildingModal=false; }
}
function actions(...items){return '<div class="actions">'+items.join('')+'</div>';}
function bar(title,buttons='') { return '<div class="bar"><h2>'+esc(title)+'</h2>'+buttons+'</div>'; }
function selectOptions(options,chosen){
  return options.map(([k,v])=>'<option value="'+esc(k)+'"'+(String(k)===String(chosen)?' selected':'')+'>'+esc(v)+'</option>').join('');
}
function field(title,input) { return '<label class="field">'+esc(title)+input+'</label>'; }
function empty(text,buttons='') { return '<div class="empty">'+icon('cube',30)+'<p>'+esc(text)+'</p>'+buttons+'</div>'; }
function mods(n){return n+' '+(n%10===1&&n%100!==11?'мод':n%10>=2&&n%10<=4&&(n%100<12||n%100>14)?'мода':'модов');}
function when(s) {
  const d=new Date(s);
  return s&&Number.isFinite(+d)?d.toLocaleDateString('ru',{day:'numeric',month:'short',year:'numeric'}):'';
}
function source(data) {
  if (!data || typeof data!=='string') return '';
  const b=data.replace(/^data:image\/(?:png|jpeg|webp|gif);base64,/i,'');
  if (/[^A-Za-z0-9+/=]/.test(b)) return '';
  const mime=b.startsWith('/9j/')?'jpeg':b.startsWith('UklG')?'webp':b.startsWith('R0lG')?'gif':'png';
  return 'data:image/'+mime+';base64,'+b;
}
function remote(m,kind='banner'){
  return idOf(m)?'https://exp.brmm.ovh/api/banner/'+encodeURIComponent(idOf(m))+'/'+kind+'_image.webp':'';
}
function img(src,lazy=true) {
  return src?'<img src="'+esc(src)+'" alt="" decoding="async" '+(lazy?'loading="lazy"':'')+' referrerpolicy="no-referrer">':'';
}
document.addEventListener('error',e=>{
  const el=e.target;
  if (el.tagName!=='IMG') return;
  if (el.parentElement?.classList.contains('tile')) el.parentElement.innerHTML=icon('cube');
  else el.remove();
},true);
function tile(src,glyph='cube') {return '<span class="tile">'+(src?img(src):icon(glyph))+'</span>';}
const sorted=()=>state.packs.slice().sort((a,b)=>(Date.parse(b.LastPlayed)||0)-(Date.parse(a.LastPlayed)||0)||a.Name.localeCompare(b.Name,'ru'));
const current=()=>state.packs.find(p=>p.Name===selected);
const findMod=id=>state.catalog.find(m=>idOf(m)===id || m.modid===id);
const active=p=>p.ModList.filter(m=>m.Enable).length;
function go(tab,name='') {
  close();
  route=tab;
  selected=name;
  $('search').value='';
  page=1;
  render(true);
}
function toCatalog(name=''){
  tag=gameVersion='';
  filter=name?'mods':'all';
  go('catalog',name);
}
function updatePack(p,previous=p.Name){
  const i=state.packs.findIndex(q=>q.Name===previous);
  if(i<0)state.packs.push(p);
  else state.packs[i]=p;
}
async function reload() {
  state=await call('state',{},true);
  render();
}
async function refresh(manual=false) {
  if (refreshing) return;
  refreshing=true;
  render();
  try{
    state.catalog=await call('refresh',{},true);
    offline=false;
    if(manual)notify('Каталог обновлён');
  }catch(e){
    offline=true;
    if(manual)report(e);
  }finally{
    refreshing=false;
    render();
  }
}
function navItem(tab,label,glyph){
  const active=route===tab || (tab==='packs'&&route==='edit');
  return button(label,()=>tab==='catalog'?toCatalog():go(tab),glyph,active?'active':'');
}
function render(top=false) {
  pageActions.clear();
  $('nav').innerHTML=navItem('home','Главная','home')+navItem('catalog','Каталог','catalog')+navItem('packs','Мои модпаки','packs');
  const recent=sorted().slice(0,6);
  $('recent').innerHTML=recent.length?'<div class="cap">Библиотека</div>'+recent.map(p=>
    '<button'+bind(()=>go('edit',p.Name))+' class="'+(route==='edit'&&selected===p.Name?'active':'')+'">'+
    tile(source(p.Imge)||source(p.Banner),'packs')+'<span class="cut">'+esc(p.Name)+'</span></button>').join(''):'';
  $('bottom').innerHTML=navItem('settings','Настройки','settings')+
    '<button class="account"'+bind(()=>state.logged?go('settings'):login())+'><span class="avatar '+(state.logged?'on':'')+'">'+
    (state.logged?esc((state.username||'Б').slice(0,1).toUpperCase()):icon('user',19))+'</span><span class="grow"><b class="cut">'+
    esc(state.logged?state.username||'Профиль':'Гость')+'</b><small>'+ (state.logged?'Аккаунт BRMM':'Войти в аккаунт')+'</small></span>'+icon('right',16)+'</button>';
  $('refresh').innerHTML=mini('Обновить каталог',()=>refresh(true),refreshing?'spin':'refresh','',refreshing);
  const titles={home:'Главная',packs:'Мои модпаки',catalog:'Каталог',settings:'Настройки',edit:'Модпак'};
  $('title').innerHTML=(route==='edit'?mini('К библиотеке',()=>go('packs'),'left'):'')+'<h1 class="cut">'+titles[route]+'</h1>';
  const view={home,packs:library,catalog,settings,edit:editor};
  contentStart=pageActions.size;
  $('content').innerHTML=(state.errors?.length&&['home','packs'].includes(route)?'<div class="bannerNote">Не удалось прочитать: '+esc(state.errors.join('\n'))+'</div>':'')+view[route]();
  if(top)$('scroll').scrollTop=0;
}
$('searchIcon').innerHTML=icon('search',17);
$('search').addEventListener('input',()=>{
  page=1;
  if(route!=='catalog'){
    route='catalog';selected='';tag=gameVersion='';filter='all';
    render(true);
    return;
  }
  // Preserve the sidebar and its potentially large local images while typing.
  for(let i=pageActions.size-1;i>=contentStart;i--)pageActions.delete(String(i));
  $('content').innerHTML=catalog();
  $('scroll').scrollTop=0;
});
document.addEventListener('keydown',e=>{
  if (busy||modal.open) return;
  if (e.ctrlKey&&e.code==='KeyK'){e.preventDefault();$('search').focus();$('search').select();}
  if (e.key==='Escape'&&route==='edit')go('packs');
});


function hero(p,editing=false) {
  const bg=source(p?.Banner);
  const last=p?.LastPlayed?when(p.LastPlayed):'';
  const meta=p?'<span>'+icon('cube',16)+mods(active(p))+'</span>'+
    (p.Version?'<span>'+icon('game',17)+'Brick Rigs '+esc(p.Version)+'</span>':'')+
    (last?'<span>'+icon('clock',15)+esc(last)+'</span>':''):
    '<span>'+icon('game',18)+'Базовая игра</span><span>Без модпака</span>';
  return '<section class="hero"'+(bg?' style="background-image:url('+bg+');background-position:center"':'')+'>'+
    '<span class="cap">'+icon(editing?'packs':last?'clock':'game',16)+
    (editing?'Моя сборка':last?'Продолжить игру':p?'Из библиотеки':'Быстрый запуск')+'</span>'+
    '<h1 class="cut" title="'+esc(p?.Name||'Brick Rigs')+'">'+esc(p?.Name||'Brick Rigs')+'</h1>'+
    '<div class="meta">'+meta+'</div>'+
    actions(button('Играть',()=>play(p,true),'play','primary'),
      editing?button('Применить',()=>play(p,false),'check'):
      p?button('Управление',()=>go('edit',p.Name),'settings'):button('Открыть каталог',()=>toCatalog(),'catalog'),
      editing?button('Изменить',()=>editPack(p),'edit'):'')+'</section>';
}
function optionCard(glyph,title,text,fn){
  return '<button class="actionCard"'+bind(fn)+'><span class="tile">'+icon(glyph,22)+'</span><span class="grow"><strong class="cut">'+
    title+'</strong><small class="cut">'+text+'</small></span>'+icon('right',17)+'</button>';
}
function options(){
  return '<div class="options">'+optionCard('plus','Создать модпак','Из каталога или своих .pak, .zip, .dll',()=>editPack())+
      optionCard('download','Импортировать','Открыть файл .brm или .brmp',importPack)+'</div>';
}
function packsGrid(list,compact=false){
  return '<div class="cards packGrid'+(compact?' compact':'')+'">'+list.map(p=>
    '<button class="card"'+bind(()=>go('edit',p.Name))+' title="'+esc(p.Name)+'"><span class="cover">'+img(source(p.Banner)||source(p.Imge))+
    '<span class="badge">'+mods(active(p))+'</span></span><span class="copy"><b class="cut">'+esc(p.Name)+'</b><small class="cut">'+
    esc([p.Author,p.Version?'Brick Rigs '+p.Version:'',when(p.LastPlayed)].filter(Boolean).join('  ·  ') || 'Локальный модпак')+'</small></span></button>'
  ).join('')+'</div>';
}
function cards(list,homePage=false){
  return '<div class="cards'+(homePage?' recommendations':'')+'">'+list.map(m=>
    '<button class="card"'+bind(()=>details(m))+' title="'+esc(m.name)+'"><span class="cover">'+img(remote(m))+
    (m.modpack?'<span class="badge lime">'+icon('packs',14)+'Модпак</span>':'')+'</span><span class="copy"><b class="cut">'+esc(m.name)+'</b>'+
    '<span class="row"><small class="cut">'+esc(m.owner?.username||'Сообщество')+'</small><span class="downloads">'+
    icon('download',13)+format.format(m.download||0)+'</span></span></span></button>'
  ).join('')+'</div>';
}
const popular=(a,b)=>(b.download||0)-(a.download||0);
function connection(){
  if(refreshing)return empty('Загрузка каталога…');
  return empty(offline?'Нет связи с каталогом. Локальные модпаки доступны.':'Каталог пока пуст.',button('Обновить',()=>refresh(true),'refresh'));
}
function home(){
  const list=sorted();
  return hero(list[0])+bar('Библиотека',list.length?button('Все модпаки',()=>go('packs'),'right','link'):'')+
    (list.length?packsGrid(list.slice(0,3),true):options())+
    bar('Рекомендуем',button('Весь каталог',()=>toCatalog(),'right','link'))+
    (state.catalog.length?cards(state.catalog.slice().sort(popular).slice(0,5),true):connection());
}
function library(){
  return options()+bar('Мои сборки · '+state.packs.length,button('Запустить без модпака',()=>play(null,true),'play','ghost'))+
    (state.packs.length?packsGrid(sorted()):empty('Здесь появятся созданные и импортированные модпаки.'));
}
const translations={
  'Client Only':'Только клиент','Client Sided':'Клиент','Server Only':'Только сервер',
  'Server Sided':'Серверная часть','Server':'Сервер','Combat':'Бои','Bricks':'Кирпичи',
  'Items':'Предметы','Low Effort':'Простые моды','Maps':'Карты','Map':'Карта','Weapons':'Оружие',
  'QoL':'Удобство','Racing':'Гонки','Replacment':'Замены','Roleplay':'Ролевые игры',
  'Sound':'Звук','Utilities':'Инструменты','Visual':'Графика','WIP':'В разработке',
  'Latest Version':'Актуальная версия','Stable Version':'Стабильная версия'
};
const translate=x=>Object.hasOwn(translations,x)?translations[x]:x;
function unique(fieldName){
  return [...new Set(state.catalog.flatMap(m=>m[fieldName]||[]))].filter(Boolean).sort((a,b)=>String(a).localeCompare(String(b),'ru',{numeric:true}));
}
function selector(label,items,current,change) {
  return '<select aria-label="'+esc(label)+'"'+bind(el=>{change(el.value);page=1;render(true);},'change')+'>'+selectOptions(items,current)+'</select>';
}
function catalog(){
  const q=$('search').value.trim().toLowerCase();
  const filtered=state.catalog.filter(m=>(filter==='all'||Boolean(m.modpack)===(filter==='packs'))&&
    (!tag||m.tags?.includes(tag))&&(!gameVersion||m.supported_versions?.includes(gameVersion))&&
    (!q||[m.name,m.description,m.owner?.username,idOf(m),...(m.tags||[]).map(translate)].join(' ').toLowerCase().includes(q)));
  filtered.sort(order==='popular'?popular:order==='new'?(a,b)=>Date.parse(b.create_time)-Date.parse(a.create_time):
    (a,b)=>String(a.name).localeCompare(String(b.name),'ru'));
  const count=Math.max(1,Math.ceil(filtered.length/24));
  page=Math.min(page,count);
  return (current()?'<div class="bannerNote row"><span class="grow cut">Добавление в «'+esc(selected)+'»</span>'+
    button('К сборке',()=>go('edit',selected),'left')+'</div>':'')+
    (offline&&state.catalog.length?'<div class="bannerNote">Нет связи с сервером. Показана последняя копия каталога.</div>':'')+
    '<div class="filters"><div class="group">'+[['all','Все'],['mods','Моды'],['packs','Модпаки']].map(([k,v])=>
      button(v,()=>{filter=k;page=1;render(true);},'',filter===k?'active':'')).join('')+'</div>'+
    selector('Категория',[['','Все категории'],...unique('tags').map(t=>[t,translate(t)])],tag,x=>tag=x)+
    selector('Версия игры',[['','Все версии'],...unique('supported_versions').map(t=>[t,translate(t)])],gameVersion,x=>gameVersion=x)+
    '<span class="grow"></span>'+selector('Сортировка',[['popular','Популярные'],['new','Сначала новые'],['abc','По алфавиту']],order,x=>order=x)+'</div>'+
    (!state.catalog.length?connection():!filtered.length?empty('Ничего не найдено.',button('Сбросить фильтры',()=>toCatalog(selected))):
    '<div class="bar"><span class="muted">Найдено: '+filtered.length+'</span>'+pager(count)+'</div>'+
    cards(filtered.slice((page-1)*24,page*24))+(count>1?'<div class="bar"><span></span>'+pager(count)+'</div>':''));
}
function pager(count){
  if(count<=1)return '';
  return '<div class="row">'+mini('Назад',()=>{page--;render(true);},'left','ghost',page===1)+
    '<span class="muted">'+page+'  /  '+count+'</span>'+mini('Далее',()=>{page++;render(true);},'right','ghost',page===count)+'</div>';
}
function versions(m){
  return m?.versions?.length ? m.versions.map((v,i)=>[i,translate(v.version_name||v.Version_name||'Версия '+(i+1))]):[[0,'Основная версия']];
}
function details(m){
  dialog(m.name,()=>{
    const tags=[...(m.tags||[]),...(m.supported_versions||[])];
    const deps=m.additional_mods||m.versions?.[0]?.additional_mods||[];
    return '<span class="cover">'+img(remote(m),false)+'</span><div class="meta"><span>'+icon('user',15)+esc(m.owner?.username||'Сообщество')+
      '</span><span>'+icon('download',15)+format.format(m.download||0)+'</span><span>'+esc(when(m.create_time))+'</span></div>'+
      '<div class="tags">'+tags.map(t=>'<span>'+esc(translate(t))+'</span>').join('')+'</div>'+
      (m.modpack?
        actions(button('Скачать модпак',()=>download(m),'download','primary')):
        '<div class="row">'+field('Версия мода','<select id="variant">'+selectOptions(versions(m),0)+'</select>')+
        (state.packs.length?field('Модпак','<select id="targetPack">'+selectOptions(sorted().map(p=>[p.Name,p.Name]),selected)+'</select>'):'')+'</div>'+
        actions(button('Создать модпак',()=>editPack(null,{m,version:Number($('variant').value)}),'plus',state.packs.length?'ghost':'primary'),
          state.packs.length?button('Добавить',()=>addTo(m,$('targetPack').value,Number($('variant').value)),'plus','primary'):'')
      )+(deps.length?'<p>Зависимости: '+esc(deps.map(d=>d.name||d.modid||d).join(', '))+'</p>':'')+
      bar('Описание')+'<p class="details">'+esc(m.descriptionmd||m.description||'Автор не указал описание.')+'</p>';
  },true);
}
async function addTo(m,name,version) {
  if(state.packs.find(p=>p.Name===name)?.ModList.some(v=>v.Modid===idOf(m))) return notify('Мод уже есть в этой сборке.');
  const p=await call('add',{name,key:idOf(m),version});
  updatePack(p);
  close();
  if(route==='catalog')selected=p.Name;
  render();
  notify('Мод добавлен в «'+p.Name+'»');
}
async function download(m){
  const p=await call('download',{key:idOf(m)});
  updatePack(p);go('edit',p.Name);notify('Модпак скачан');
}
async function importPack() {
  const p=await call('import');
  if(p){updatePack(p);go('edit',p.Name);notify('Модпак импортирован');}
}
function exportPack(p) {
  dialog('Экспорт модпака',()=>'<p>В файле .brm сохраняется состав сборки. Возьмите .brmp, чтобы включить в архив и локальные файлы.</p>'+
    actions(...[false,true].map(portable=>button(portable?'Архив .brmp':'Список .brm',async()=>{
      if(await call('export',{name:p.Name,portable})){close();notify('Модпак экспортирован');}
    },'export',portable?'primary':''))));
}
function removePack(p) {
  dialog('Удалить модпак?',()=>'<p>Модпак «'+esc(p.Name)+'» исчезнет из библиотеки. Скачанные файлы останутся на диске.</p>'+
    actions(button('Отмена',close),button('Удалить',async()=>{
      await call('delete',{name:p.Name});
      state.packs=state.packs.filter(q=>q.Name!==p.Name);go('packs');notify('Модпак удалён');
    },'trash','danger')));
}
function editPack(p=null,addition=null) {
  const draft=p?{...p}:{Name:'',Author:state.username||'',Description:'',Version:'1.11',ModLoader:'None',ModList:[],Banner:'',Imge:''};
  const input=(key,max,attrs='')=>'<input id="'+key+'" value="'+esc(draft[key])+'" maxlength="'+max+'" '+attrs+'>';
  function imageButton(key,label){
    return '<div class="row grow"><span id="preview'+key+'">'+tile(source(draft[key]),'photo')+'</span>'+
      button(label,async()=>{
        const b=await call('image');
        if (b){draft[key]=b;$('preview'+key).innerHTML=tile(source(b));}
      })+mini('Убрать изображение',()=>{draft[key]='';$('preview'+key).innerHTML=tile('','photo');},'x')+'</div>';
  }
  async function save(){
    for(const key of ['Name','Description','Author','Version','ModLoader'])draft[key]=$(key).value.trim();
    if(!draft.Name)return notify('Укажите название.',true);
    const result=await call('save',{old:p?.Name??null,pack:draft});
    updatePack(result,p?.Name);
    go('edit',result.Name);
    if(addition)await addTo(addition.m,result.Name,addition.version);
    else notify(p?'Изменения сохранены':'Модпак создан');
  }
  dialog(p?'Изменить модпак':'Новый модпак',()=>'<form'+bind(save,'submit')+'>'+
    (addition?'<p>В модпак будет добавлен «'+esc(addition.m.name)+'».</p>':'')+
    field('Название',input('Name',110,'required autofocus placeholder="Название сборки"'))+
    field('Описание','<textarea id="Description" maxlength="4000" rows="2">'+esc(draft.Description)+'</textarea>')+
    '<div class="row">'+field('Автор',input('Author',120))+field('Версия игры',input('Version',35))+
    field('Загрузчик','<select id="ModLoader">'+selectOptions([['None','Без загрузчика'],['Brickworks','Brickworks']],draft.ModLoader)+'</select>')+'</div>'+
    '<div class="row">'+imageButton('Banner','Обложка')+imageButton('Imge','Значок')+'</div>'+
    actions(button('Отмена',close),'<button type="submit" class="primary">'+(p?'Сохранить':'Создать модпак')+'</button>')+'</form>',true);
}


async function changeMods(p,list){
  try{
    const next=await call('save',{old:p.Name,pack:{...p,ModList:list}});
    updatePack(next);
  }finally{render();}
}
function modRow(p,entry,index){
  const local=entry.Modid.startsWith('LOCAL&');
  const m=local?null:findMod(entry.Modid);
  const change=fields=>changeMods(p,p.ModList.map((v,i)=>i===index?{...v,...fields}:v));
  const name=m?.name||(local?entry.Modid.slice(6):entry.Modid);
  const available=versions(m);
  if(!available.some(([i])=>i===entry.version))available.push([entry.version,'Версия '+(entry.version+1)]);
  const subtitle=local?'Локальный мод':!m?'Нет в каталоге':
    m.modversion!==entry.ModVersion?'Доступно обновление':m.owner?.username||'Мод из каталога';
  return '<div class="item">'+tile(remote(m,'icon'),local?'folder':'cube')+
    '<div class="grow"><b class="cut" title="'+esc(name)+'">'+esc(name)+'</b><small class="cut">'+esc(subtitle)+'</small></div>'+
    (m?mini('Подробнее',()=>details(m),'catalog'):'')+
    (available.length>1?'<select aria-label="Версия мода"'+bind(el=>change({version:Number(el.value)}),'change')+'>'+
      selectOptions(available,entry.version)+'</select>':'')+
    '<input type="checkbox" class="switch" aria-label="Включить '+esc(name)+'"'+
    (entry.Enable?' checked':'')+bind(el=>change({Enable:el.checked}),'change')+'>'+
    mini('Убрать из модпака',()=>dialog('Убрать мод?',()=>'<p>«'+esc(name)+'» будет исключён из состава сборки.</p>'+
      actions(button('Отмена',close),button('Убрать',async()=>{
        await changeMods(p,p.ModList.filter((_,i)=>i!==index));close();
      },'trash','danger'))),'trash')+'</div>';
}
async function addLocal(dropped=false) {
  const p=current();
  if(route!=='edit'||!p||modal.open||busy){
    notify('Чтобы добавить свои файлы, откройте модпак и перетащите файлы в окно.');
    return;
  }
  const next=await call('local',{name:p.Name,dropped});
  if(!next)return;
  updatePack(next);
  render();
  const n=next.ModList.length-p.ModList.length;
  notify(n?'Добавлено: '+mods(n):'Эти файлы уже есть в сборке.');
}
window.brmmDrag=active=>$('drop')?.classList.toggle('drag',Boolean(active)&&!busy&&!modal.open);
window.brmmDrop=count=>{if(count>0)addLocal(true).catch(report);};
function editor(){
  const p=current();
  if(!p)return empty('Модпак не найден.',button('Открыть библиотеку',()=>go('packs')));
  return hero(p,true)+
    '<div class="bar"><div class="grow"><h2>Состав · '+p.ModList.length+'</h2><small>Включено: '+active(p)+
    (p.ModLoader==='Brickworks'?'  ·  Brickworks':'')+'</small></div>'+
    actions(button('Из каталога',()=>toCatalog(p.Name),'plus','primary'),
      button('Экспорт',()=>exportPack(p),'export'),mini('Удалить модпак',()=>removePack(p),'trash','danger'))+'</div>'+
    (p.Description?'<p class="description">'+esc(p.Description)+'</p>':'')+
    '<button id="drop"'+bind(()=>addLocal())+'>'+icon('folder',23)+
    '<span class="grow"><strong>Добавить свои моды</strong><small>Перетащите .pak, .zip или .dll сюда</small></span><span class="picker">Выбрать файлы</span></button>'+
    '<div class="list">'+p.ModList.map((v,i)=>modRow(p,v,i)).join('')+'</div>';
}
async function chooseGame(){
  if(!await call('game')) return false;
  await reload();
  return true;
}
async function play(p,launch){
  if(!state.valid){
    dialog('Укажите папку игры',()=>'<p>Выберите корневую папку Brick Rigs в библиотеке Steam. Внутри неё должна быть папка BrickRigs.</p>'+
      actions(button('Отмена',close),button('Выбрать папку',async()=>{
        if(await chooseGame()){close();await play(p,launch);}
      },'folder','primary')));
    return;
  }
  const {manual,disabled,loader}=await call('inspect');
  const count=p?active(p):0;
  const files=(title,list)=>list.length?'<p>'+title+' · '+list.length+'</p><div class="item">'+esc(list.join('\n'))+'</div>':'';
  const risk=count||p?.ModLoader==='Brickworks'||manual.length||disabled.length;
  async function run(choice){
    close();
    await call('run',{name:p?.Name??null,choice,launch});
    await reload();
    notify(launch?'Запрос на запуск отправлен в Steam.':'Сборка применена.');
  }
  dialog(launch?'Запуск Brick Rigs':'Применить сборку',()=>
    '<p><b>'+esc(p?.Name||'Без модпака')+'</b> · '+mods(count)+
    (launch?' · Запуск через Steam':' · Без запуска игры')+'</p>'+
    (risk?'<p>Архивы и DLL могут содержать исполняемый код. Используйте только моды из доверенных источников.'+
      (!loader&&(count||p?.ModLoader==='Brickworks')?' Если потребуется, будет установлен Brickworks.':'')+'</p>':'')+
    (manual.length||disabled.length?
      '<h3>Как поступить с ручными модами?</h3>'+
      files('Включены',manual)+files('Ранее отключены',disabled)+
      '<p>«Оставить как есть» сохраняет текущее состояние файлов. Отключённые моды можно вернуть при следующем переключении сборки.</p>'+
      actions(manual.length?button('Отключить',()=>run('disable')):'',disabled.length?button('Восстановить',()=>run('restore')):'',
        button('Оставить как есть',()=>run('keep'),launch?'play':'check','primary')):
      actions(button('Отмена',close),button(launch?'Играть':'Применить',()=>run('keep'),launch?'play':'check','primary'))),
      Boolean(manual.length||disabled.length));
}
async function cancelLogin(){
  await call('cancelLogin',{},true);
}
async function browserLogin(){
  loginPending=true;
  dialog('Вход через браузер',()=>'<p>Подтвердите вход на сайте BRMM. Окно ожидает ответ в течение пяти минут.</p>'+
    actions(button('Отменить вход',cancelLogin)));
  try{
    await call('browser',{},true);
    await reload();
    close();notify('Вход выполнен');
  }catch(e){
    close();
    if(e.message!=='Вход отменён')throw e;
    notify(e.message);
  }finally{loginPending=false;}
}
function login(){
  async function submit(){
    const token=$('token').value.trim();
    if(!token)return notify('Введите токен',true);
    await call('login',{token});
    await reload();close();notify('Вход выполнен');
  }
  dialog('Вход в BRMM',()=>'<div class="stack">'+button('Войти через браузер',browserLogin,'link','primary')+
    '<p>На время входа BRMM станет обработчиком ссылок brmm://. После завершения вернётся прежняя настройка.</p></div>'+
    '<form'+bind(submit,'submit')+'>'+field('Или используйте токен','<input type="password" id="token" required autocomplete="off" placeholder="Токен BRMM">')+
    '<small>Токен защищён Windows и хранится в общих настройках BRMM.</small>'+
    actions('<button type="submit">Войти по токену</button>')+'</form>');
}
function logout(){
  dialog('Выйти из аккаунта?',()=>'<p>Токен будет удалён из общих настроек BRMM. Сохранённые модпаки останутся в библиотеке.</p>'+
    actions(button('Отмена',close),button('Выйти',async()=>{
      await call('logout');await reload();close();
    },'','danger')));
}
function settings(){
  return '<section class="panel"><div class="row">'+tile('','game')+
    '<h2 class="grow">Brick Rigs</h2><span class="'+(state.valid?'lime':'muted')+'">'+(state.valid?'Игра найдена':'Папка не найдена')+'</span></div>'+
    '<p>'+esc(state.game||'Укажите корневую папку Brick Rigs в библиотеке Steam.')+'</p>'+
    '<div class="row">'+button('Выбрать папку',chooseGame,'folder')+
    '<span class="muted">Brickworks · '+(state.loader?'установлен':'не определён')+'</span></div></section>'+
    '<section class="panel"><div class="row">'+tile('','user')+'<h2 class="grow">'+esc(state.logged?state.username||'Аккаунт BRMM':'Гость')+'</h2>'+
    (state.logged?button('Выйти',logout,'','danger'):button('Войти в аккаунт',login,'user','primary'))+'</div>'+
    '<p>Настройки и модпаки доступны обеим версиям BRMM. Закрывайте другую версию перед внесением изменений.</p></section>'+
    '<section class="panel"><div class="row">'+tile('','catalog')+'<h2 class="grow">Каталог · '+state.catalog.length+'</h2>'+
    button('Обновить',()=>refresh(true),refreshing?'spin':'refresh','',refreshing)+'</div>'+
    '<p>'+(offline?'Сервер недоступен. ':'')+'При применении модпака BRMM проверяет версии включённых модов по загруженному каталогу и скачивает обновления.</p></section>';
}
async function start(){
  $('content').innerHTML=empty('Загрузка библиотеки…');
  await reload();
  await refresh();
}
start().catch(e=>{
  $('content').innerHTML=empty(e.message,button('Повторить',start,'refresh'));
});
