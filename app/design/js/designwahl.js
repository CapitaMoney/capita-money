/* Themen (P06 Regel 47): drei Faktoren – Hintergrund / Menü + feste Teile / scrollender Inhalt.
   Läuft im <head> vor dem Zeichnen. „Automatisch“ folgt der Hell/Dunkel-Einstellung des Geräts (hell | dunkel).
   Wahl je Besucher gemerkt. Pulldown im Fuß nur, wenn params.designwahl = true (config/_default/hugo.toml). */
(()=>{
  const THEMEN=[   /* [Name, Grund/Rahmen/Inhalt, Beschriftung] */
    ["auto","","Thema: automatisch (Gerät hell/dunkel)"],
    ["hell","stahl-dunkel/stahl-hell/papier","Hell: Papier · helles Metall · Stahl-Guilloche"],
    ["dunkel","bankpapier/druckplatte-dunkel/wildleder","Dunkel: Wildleder · dunkle Druckplatte · Banknote"],
    ["wildleder","bankpapier/wildleder/wildleder","Alles Wildleder · Banknote"],
    ["altpapier","bankpapier/altpapier/altpapier","Alles altes Papier · Banknote"],
    ["papier","stahl-dunkel/papier/papier","Alles helles Papier · Stahl-Guilloche"]];
  const lies=(k,d)=>{try{return localStorage.getItem(k)||d}catch(_){return d}};
  const merk=(k,v)=>{try{localStorage.setItem(k,v)}catch(_){}};
  const r=document.documentElement;
  const dunkel=window.matchMedia?matchMedia("(prefers-color-scheme: dark)"):{matches:false};
  let thema=lies("kontor-thema","auto");
  function setze(){
    let t=THEMEN.find(x=>x[0]===thema)||THEMEN[0];thema=t[0];
    if(t[0]==="auto")t=THEMEN.find(x=>x[0]===(dunkel.matches?"dunkel":"hell"));
    const [g,f,p]=t[1].split("/");r.dataset.grund=g;r.dataset.rahmen=f;r.dataset.paneel=p}
  setze();
  if(dunkel.addEventListener)dunkel.addEventListener("change",()=>{if(thema==="auto")setze()});
  document.addEventListener("DOMContentLoaded",()=>{
    const z=document.getElementById("designwahl");if(!z)return;
    const s=document.createElement("select");s.title="Thema";s.setAttribute("aria-label","Thema");
    for(const [w,,t] of THEMEN){const o=document.createElement("option");o.value=w;o.textContent=t;o.selected=w===thema;s.append(o)}
    s.onchange=()=>{thema=s.value;merk("kontor-thema",thema);setze()};z.append(s)});
})();
