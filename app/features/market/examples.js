// SPDX-License-Identifier: AGPL-3.0-only
// Offers the demo shows (play.js): made up, by nobody, for nobody. They show
// what the market is for: things, files, help online, something given away,
// a package, the 1-cent corner. Each in the languages of the app; a seller
// writes in one language, so these are data and not texts of the app.
const id = (n) => n.toString(16).padStart(64, "0");
const seller = (n) => (0xe0 + n).toString(16).repeat(32);
const DE = [{ to: "DE", cash: 500, currency: "EUR" }], WORLD = [...DE, { to: null, cash: 1400, currency: "EUR" }];

/** [number, seller, what every language shares, { en: [title, text], de: [title, text] }] */
const LIST = [
  [1, 1, { kind: "thing", category: 22, price: 900, country: "DE", place: "79098 Freiburg", pickUp: true, post: WORLD },
    { en: ["Raspberry Pi 4 with case", "Runs, used for two years as a radio. With power supply and memory card."], de: ["Raspberry Pi 4 mit Gehäuse", "Läuft, zwei Jahre als Radio benutzt. Mit Netzteil und Speicherkarte."] }],
  [2, 2, { kind: "work", category: 1, price: 4, sample: { id: id(902), bytes: 480000 }, work: { id: id(802), bytes: 5200000 }, age: 0 },
    { en: ["Harbour at night", "Slow piano, four minutes. Recorded at home in one go."], de: ["Hafen bei Nacht", "Langsames Klavier, vier Minuten. Zu Hause in einem Zug aufgenommen."] }],
  [3, 3, { kind: "thing", category: 20, price: 100, country: "DE", place: "10115 Berlin", pickUp: true, post: [], gift: true },
    { en: ["Two boxes of apples", "From our garden, too many for us. In front of the door in the yard, every evening until eight."], de: ["Zwei Kisten Äpfel", "Aus unserem Garten, zu viele für uns. Vor der Tür im Hof, jeden Abend bis acht."] }],
  [4, 4, { kind: "service", category: 42, price: 1200 },
    { en: ["Guitar lesson for beginners, one hour", "By video call, in English or Spanish. You need any guitar with six strings."], de: ["Gitarrenstunde für Anfänger, eine Stunde", "Per Videoanruf, auf Deutsch oder Spanisch. Sie brauchen irgendeine Gitarre mit sechs Saiten."] }],
  [5, 2, { kind: "work", category: 1, price: 1, corner: 1, label: 1, sample: { id: id(905), bytes: 160000 }, work: { id: id(805), bytes: 900000 }, age: 0 },
    { en: ["Rain on a tin roof", "Forty seconds, for falling asleep or for your film."], de: ["Regen auf dem Blechdach", "Vierzig Sekunden, zum Einschlafen oder für Ihren Film."] }],
  [6, 5, { kind: "thing", category: 27, price: 1500, country: "PT", place: "Porto", pickUp: true, post: [{ to: null, cash: 900, currency: "EUR" }] },
    { en: ["Bowl of olive wood", "Turned by hand, 22 cm. Each one looks different; this is the one you get."], de: ["Schale aus Olivenholz", "Von Hand gedreht, 22 cm. Jede sieht anders aus; diese hier bekommen Sie."] }],
  [7, 6, { kind: "work", category: 6, price: 150, work: { id: id(807), bytes: 2400000 }, sample: { id: id(907), bytes: 90000 }, age: 0 },
    { en: ["Sewing pattern: apron with two pockets", "PDF in true size for A4 and Letter, with a line to measure. One evening of work."], de: ["Schnittmuster: Schürze mit zwei Taschen", "PDF in wahrer Größe für A4 und Letter, mit Messlinie. Ein Abend Arbeit."] }],
  [8, 2, { kind: "work", category: 1, price: 4, parts: [id(2), id(5)], age: 0 },
    { en: ["Harbour and rain, together", "The piano and the roof in one package."], de: ["Hafen und Regen zusammen", "Das Klavier und das Dach in einem Paket."] }],
  [9, 7, { kind: "thing", category: 24, price: 300, country: "DE", place: "50667 Köln", pickUp: true, post: DE },
    { en: ["Wooden train, 14 parts", "Three children long, still complete. One wagon has a tooth mark."], de: ["Holzeisenbahn, 14 Teile", "Drei Kinder lang, noch vollständig. Ein Wagen hat einen Zahnabdruck."] }],
  [10, 4, { kind: "service", category: 40, price: 600 },
    { en: ["I check your letter in Spanish", "Up to two pages, back the next day."], de: ["Ich prüfe Ihren Brief auf Spanisch", "Bis zwei Seiten, am nächsten Tag zurück."] }],
];
const REST = { photos: [], work: null, sample: null, listen: null, country: null, place: "", pickUp: false, post: [], age: null, label: null, parts: [], corner: null, ticket: null, gift: false, declared: true };

/** As `find` of the engine gives them, in the language of the app. */
export const examples = (lang, today) => LIST.map(([n, who, more, words]) => {
  const [title, text] = words[lang] ?? words.en;
  return { seller: seller(who), hash: id(1000 + n), way: "example", offer: { ...REST, ...more, id: id(n), title, text, lang: words[lang] ? lang : "en", since: today - n } };
});
