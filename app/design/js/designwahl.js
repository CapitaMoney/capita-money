/* Schriftgröße (Regel 52): A− 100 % A+ im Kopf, Faktor auf die Grundgröße, je Besucher gemerkt (Browser-Speicher, kein Cookie, Regel 53).
   Themen (P06 Regel 47): drei Faktoren – Hintergrund / Menü + feste Teile / scrollender Inhalt.
   Läuft im <head> vor dem Zeichnen. Standard: helles Papier, keine Automatik nach Gerät (Regel 69).
   Wahl je Besucher gemerkt. Pulldown im Fuß nur, wenn params.designwahl = true (config/_default/hugo.toml). */
(()=>{
  const THEMEN=[   /* [Name, Grund/Rahmen/Inhalt, Beschriftung in der Liste, Kurzform im geschlossenen Feld]; Standard = data-standard, sonst papier (Regel 69, 88) */
    ["ruhig","ruhig-hell/ruhig-hell/ruhig-hell","Ruhig hell: cremeweiß · flache Paneele","Thema: ruhig hell"],
    ["ruhig-note","ruhig-note/ruhig-hell/ruhig-hell","Ruhig hell mit Banknoten-Guilloche im Hintergrund","Thema: ruhig + Banknote"],
    ["ruhig-stahl","ruhig-stahl/ruhig-dunkel/ruhig-dunkel","Ruhig dunkel mit Stahl-Gravur im Hintergrund","Thema: ruhig dunkel + Stahl"],
    ["ruhig-dunkel","ruhig-dunkel/ruhig-dunkel/ruhig-dunkel","Ruhig dunkel: weiches Dunkel · flache Paneele","Thema: ruhig dunkel"],
    ["papier","stahl-dunkel/papier/papier","Helles Papier · Stahl-Guilloche","Thema: helles Papier"],
    ["altpapier","bankpapier/altpapier/altpapier","Altes Papier · Banknote","Thema: altes Papier"],
    ["wildleder","bankpapier/wildleder/wildleder","Wildleder · Banknote","Thema: Wildleder"],
    ["hell","stahl-dunkel/stahl-hell/papier","Hell: Papier · helles Metall · Stahl-Guilloche","Thema: Hell (Metall)"],
    ["dunkel","bankpapier/druckplatte-dunkel/wildleder","Dunkel: Wildleder · dunkle Druckplatte · Banknote","Thema: Dunkel (Druckplatte)"]];
  const lies=(k,d)=>{try{return localStorage.getItem(k)||d}catch(_){return d}};
  const merk=(k,v)=>{try{localStorage.setItem(k,v)}catch(_){}};
  const r=document.documentElement;
  /* Standard je Seite: data-standard am <html> (params.standardThema); "ruhig" folgt dem Gerät (hell/dunkel) */
  /* Zwei-Themen-Knopf (Regel 93): data-themen="hell,dunkel" = nur diese zwei Themen, ein Knopf statt Pulldown */
  const paar=(r.dataset.themen||"").split(",").filter(Boolean);
  const dunkel=!!(matchMedia&&matchMedia("(prefers-color-scheme: dark)").matches);
  let std=r.dataset.standard||"papier";
  if(paar.length===2)std=paar[dunkel?1:0];
  else if(std==="ruhig"&&dunkel)std="ruhig-dunkel";
  let thema=lies("kontor-thema",std);
  if(paar.length===2&&!paar.includes(thema))thema=std;
  function setze(){
    const t=THEMEN.find(x=>x[0]===thema)||THEMEN[0];thema=t[0];
    const [g,f,p]=t[1].split("/");r.dataset.grund=g;r.dataset.rahmen=f;r.dataset.paneel=p}
  setze();
  const STUFEN=[.8,.9,1,1.12,1.25,1.4,1.6];
  let groesse=+lies("kontor-groesse","1");if(!STUFEN.includes(groesse))groesse=1;
  r.style.setProperty("--groesse",groesse);
  document.addEventListener("DOMContentLoaded",()=>{
    const k=document.getElementById("groesse");
    if(k){
      const knopf=(text,label)=>{const b=document.createElement("button");b.type="button";b.textContent=text;b.title=label;b.setAttribute("aria-label",label);k.append(b);return b};
      const klein=knopf("A−","Schrift kleiner"),mitte=knopf("","Schriftgröße zurück auf 100 %"),gross=knopf("A+","Schrift größer");
      const zeige=()=>{r.style.setProperty("--groesse",groesse);mitte.textContent=Math.round(groesse*100)+" %";
        const i=STUFEN.indexOf(groesse);klein.disabled=i===0;gross.disabled=i===STUFEN.length-1;merk("kontor-groesse",String(groesse))};
      const schritt=d=>{groesse=STUFEN[Math.min(STUFEN.length-1,Math.max(0,STUFEN.indexOf(groesse)+d))];zeige()};
      klein.onclick=()=>schritt(-1);gross.onclick=()=>schritt(1);mitte.onclick=()=>{groesse=1;zeige()};
      mitte.textContent=Math.round(groesse*100)+" %";klein.disabled=groesse===STUFEN[0];gross.disabled=groesse===STUFEN[STUFEN.length-1]}
    const tks=[...document.querySelectorAll(".themenknopf")];
    if(tks.length&&paar.length===2){
      const h=document.documentElement.dataset;   /* Beschriftung aus i18n (Regel 108): data-t-hell / data-t-dunkel */
      const zeige=()=>{const istDunkel=thema===paar[1];for(const tk of tks){tk.textContent=istDunkel?"☀":"☾";
        const w=istDunkel?(h.tHell||"Light theme"):(h.tDunkel||"Dark theme");tk.title=w;tk.setAttribute("aria-label",w)}};
      for(const tk of tks)tk.onclick=()=>{thema=thema===paar[1]?paar[0]:paar[1];merk("kontor-thema",thema);setze();zeige()};
      zeige()}
    const z=document.getElementById("designwahl");if(!z)return;
    const s=document.createElement("select");s.title="Thema";s.setAttribute("aria-label","Thema");
    for(const [w] of THEMEN){const o=document.createElement("option");o.value=w;s.append(o)}
    /* geschlossen: Kurzform des gewählten Themas; aufgeklappt: lange Erklärungen (Text wird beim Öffnen getauscht) */
    const text=lang=>{for(const o of s.options){const t=THEMEN.find(x=>x[0]===o.value);o.textContent=lang?t[2]:t[3]}};
    const zu=()=>{text(false)};s.value=thema;zu();
    s.addEventListener("mousedown",()=>text(true));s.addEventListener("keydown",()=>text(true));
    s.addEventListener("blur",zu);s.addEventListener("change",()=>{zu()});
    s.onchange=()=>{thema=s.value;merk("kontor-thema",thema);setze();zu()};z.append(s)});
})();
