# Capita app – prototype

Clickable, installable prototype of the Capita app. On its own it is a demo: nothing leaves the device, no chain, no server. On a test network the money is the ledger's ([ADR 0027](../docs/adr/0027-money-on-chain-in-the-app.md)). Concept: [`docs/app-concept.md`](../docs/app-concept.md). Why a web app: [ADR 0015](../docs/adr/0015-app-web-first.md).

## Try it
```
cd app
python3 -m http.server 8000
```
Open http://localhost:8000 – on a phone: same network, the computer's address instead of `localhost`. You → Settings → Demo has "A friend pays you 2.00", "One week later" and "Start again".

The money screens with a ledger, without building a chain: `node tests/play-network.mjs` and open the address it prints (a stand-in for node and identity service – it checks no signature and forgets everything when stopped). `/play/verify?born=1990-05-17&ago=3` verifies the newest account as if three days ago, `/play/pay?cents=250` pays it; `/play/mail` lets the identity service confirm e-mail addresses (no mail is sent), `/play/years` turns the years of life on.

## Test
```
cd app
npm test
```
Tests cover `features/wallet/logic.js` (the demo: start grant, verification, Capita by age, claim window, no debt, amounts), `features/wallet/money.js` (the ledger's money as the screens show it), `chain/` (the calls sent and the values read; the same bytes are checked by the runtime), the voting feature, and the app as core plus features (`tests/features.test.mjs`: every manifest, each feature switched off in turn, imports only through the core, the move of old storage keys, what the offline shell caches).

The built app on simulated phones and in the engines of Safari, Firefox and Chrome: [`tests/phones/`](tests/phones/README.md).

## Core and features (ADR 0034 point 5)
The app is a small core and features it loads from one list, `features/list.js`. A feature is a folder `features/<id>/` whose `index.js` exports a `manifest` (id, the room of its screens, screens, start screen, rows on the front screens of the rooms, the slots of core screens it fills, the rule namespaces it follows, the core services it uses, the events it hears and sends), its screens as `html`, its `parts` for the core's slots and `install(core)`. `core/loader.js` says what each field holds and checks it; the core gives a feature only the services its manifest names. Features never import each other: they talk through the core's services and its event bus (`core/bus.js`) – for example "verify.done" (the wallet books the age in Capita) or "verify.for" (the helper asks the verify feature to check someone else's document). What a feature keeps on the device starts with its id (`wallet.book`, `voting.secret`); the core's keys start with `core.`. Old keys from before the split move once (`core/store.js`), so nobody testing loses anything.

**Rooms, news, lock, doors (ADR 0180):** every screen is in one of five rooms – Money, Market, Talk, Vote, You (`core/rooms.js`); the bar leads to the front screen of each, from 900 pixels it stands at the side with the list beside the open item. Features write nothing on Money: they hand in news (`core.news(name, note)`, `core/notes.js`); the core shows one as the card on Money and all under the bell. What is not open yet carries `data-lock="vote"` and stands grey; a tap says why and leads to the missing step and back (`core/lock.js`). A door (`doors/<id>.json`, link `?door=<id>`) changes the first sentence and the first screen. All values: `rules/app.toml`, mirrored in `core/rules.js`.

**Without an account (ADR 0181):** a screen says in its manifest who may open it: `account: "any"` (everybody who looks around; every front screen), `"need"` (the default) or `"none"` (before the account). Buttons to a "need" screen stand grey by themselves. A button may also name a way instead of a screen: `look`, `first` (where a new person lands), `join` (to an account and back here), `onward` (back to what was locked). A manifest's `visit` names a screen shown once before looking around. Before there is an account there is no key: ask `account.exists()` before `device.account()`, and read public things with `device.on()`.

**Texts as content packages (ADR 0041):** help and later rule explanations and translations are Markdown in `texts/<book>/<lang>/`; `npm run content` packs and signs them into `content/` (`texts/README.md`). The `help` feature shows the book "help".

**Switching a feature off:** take it off `features/list.js`; the folder can stay. Its screens, buttons and parts disappear, the rest works (tested for each feature). **A new feature:** a new folder with its manifest, one line in the list, its files in `sw.js`.

| Feature | Screens | What |
|---|---|---|
| `wallet` | gift, verified, year, receive, send, amount, sent, history (+ balance and recent on Money, the days left in You, demo in settings) | the money – the ledger's on a test network (ADR 0027), else the demo (`logic.js`); `money.js`: the ledger's money as the screens show it; `price.js`: the price recommendation (rule 2) by the World Bank's price levels (`prices.json`, rebuilt yearly with `scripts/price-levels.mjs`) and daily exchange rates from cdn.jsdelivr.net, read only once a person has chosen a country |
| `join` | age, email, emailcode | from looking around to an account: the age wheel, the address and its code (ADR 0181); the name and the key are the core's |
| `market` | market, search, offer (everybody); buy, orders, order, complaint; library, player, viewer, ticket (what was bought, ADR 0183), bring, passing (another phone, passing files on, ADR 0188); quick, sell, upload, shelf, sales, packages | the market (ADR 0182), closed until `market.open`: `market.js` does the work on a network, `play.js` with `examples.js` in the demo; `buy.js`, `sell.js`, `files.js` are the screens, `names.js` their words. Selling quickly (ADR 0187): `quick.js` is the screen, `eyes.js` the camera, `codes.js` reads barcodes, `picture-worker.js` with `picture.wasm`, `picture.model` and `picture.words` proposes names on the phone (`scripts/build-picture-wasm.sh`), `things.js` has the words to tap, `lookup.js` the door to open collections (off) |
| `shop` | shop-order, shop-orders | paying the order of a shop (ADR 0091) |
| `kudos` | kudos, kudos-reserve (+ a waiting kudos in the news) | the kudos button (rule 38): the link a creator puts on their own site (`integrations/wordpress/kudos-button` makes a button and badge of it); a followed link waits in the news, the wallet sends it ("wallet.give") and writes "Kudos to …" |
| `verify` | verify, doc, check, handover | verification on this phone (chip and face) or handed to a phone (ADR 0021, 0024, 0025) |
| `devices` | devices, adddevice, link | the devices of one account, linking a new one, the main device (ADR 0020) |
| `helper` | helper | help someone verify: scan their code, then the verify feature checks their document |
| `network` | network | joining and leaving a test network |
| `statistics` | statistics | what the ledger counts itself: three numbers, what people got, curves, members by age (ADR 0184); `page.js` loads with the page |
| `tour` | tour (+ one card a day on Money) | the guided tour: stops as data in `stops.js`, what was seen stays on the phone (ADR 0184) |
| `cases` | cases, case, reported | quarrels others decide: saying one's side, reading and answering as a member of the board or a jury, the board's reports; others say „cases.open" and ask „cases.state" (ADR 0196). Off with `deciders.on` |
| `report` | report, reports | reporting an offer, a work, a message, a room or a person: the market's module seals it for the board, a stolen registered work goes on the ledger; others say „report.about" and ask „report.hidden" (ADR 0184, 0196) |
| `voting` | polls, poll, ratings (handing in the month's ratings of the chat, ADR 0173), trustee (making the key, counting polls and the answers of juries); „voting.seal" seals the answer of somebody drawn (ADR 0196) | secret polls on the test network (ADR 0035) |

## Files
| File | What |
|---|---|
| `index.html` | the shell and the core's screens (welcome, name, home, news, you, settings, door, locked, scan) with the slots features fill, the bar with the rooms |
| `design/css/measures.css` | the app's one scale: letters, spaces, corners, heights, widths, the few colours of its own (ADR 0185) |
| `design/css/app.css` | the app's layout; it says no colour and no size, nor do the styles of the features (`tests/looks.test.mjs`) |
| `design/` | the "Kontor" design, the same files as the websites – copied from the shared content base by `scripts/sync-design.mjs`, never edited here (except `css/app.css` and `css/measures.css`) |
| `core/theme.js` | the words for the letter sizes, the system bar's colour, the calm bar once the page is scrolled |
| `core/words.js` | the app's name (SysTr) and the unit's (Given/Givens), set once; texts say `{app}`, `{units}` |
| `core/lang.js`, `lang/de.json` | the app in English and German (ADR 0047): the language follows the phone; every text is written in English and is its own key; `lang/de.json` holds the German beside it; `npm run lang -- de` lists what is missing |
| `app.js` | starts the core |
| `core/rooms.js`, `core/notes.js`, `core/lock.js`, `core/doors.js`, `core/rules.js`, `doors/` | the rooms, the news and the one card, what is grey until when, the ways in, the layout values (ADR 0180) |
| `core/index.js` | navigation, the account's name, toast, settings, the code scanner, loading the features |
| `core/loader.js`, `core/bus.js`, `core/store.js`, `core/ui.js` | the feature contract, the event bus, storage with prefixes and the move of old keys, words and small pieces of screens |
| `core/device.js` | this device on a test network: its key, its account, acting on the chain, reading and paying money, the hand-over box (ADR 0025) |
| `core/scan.js` | reading QR codes with the camera (the browser's detector, else `vendor/jsQR.js`) |
| `core/content.js`, `core/md.js` | texts as signed Markdown packages (ADR 0041): fetched from any mirror, checked by hash and signature, kept on the device; shown as plain elements, never HTML |
| `chain/calls.js`, `chain/xxhash.js` | the calls these screens send and the chain state they read; vectors `tests/call-vectors.json` (checked by the runtime) and `tests/state-vectors.json` (written by the runtime) |
| `native/` | the phone's chip reader, film, phone check, direct connections and cards with a PIN (`card.js`, `card-openpgp.js`, ADR 0195) – Capacitor plugins |
| `features/` | the features above |
| `sw.js`, `manifest.webmanifest`, `icons/` | install and offline |
| `vendor/qrcode.mjs` | QR code generator, MIT, Kazuhiko Arase |
| `vendor/jsQR.js` | QR code reader jsQR 1.4.0, Apache-2.0, Cosmo Wolfe (licence beside it) |
| `design/fonts/` | Manrope, IBM Plex Sans for other scripts, IBM Plex Serif (SIL OFL 1.1, licences beside them) |

A new text: write it in English – in markup as it is, in code as `t("…")` with `{name}` for values – and add its German to `lang/de.json` in the same change (`npm test` fails otherwise). German: Sie, no gendering.

Changing a rule value: change it in `rules/alpha.toml` and in `RULES` in `features/wallet/logic.js` (the demo only – on a test network the app reads the rules from the chain).

## Test network (build plan step 5)
Without one the app is the demo above. You → Settings → *Test network* (or a link `…/?node=http://HOST:9944&service=http://HOST:8787`) joins a test chain (`capita-node --dev --rpc-cors all`) and an identity service (`capita-issuer`, with `[checks.document]` for passports) on a computer in the same network. Then:
- the device makes its money key (security chip in the phone apps, else a passkey, else a key the browser keeps) and opens its account on the chain;
- **Verify**: on a checked phone with NFC – passport number, birth and expiry date (or the six digits of an ID card), the chip, the face; elsewhere – a QR code for a phone (own or a helper's);
- **Help someone verify** (You): scan their code, their document, their face; the claim goes back to their device;
- **Your devices** (You): the account's devices, "Use Capita on another device" (the new device chooses "I already use Capita on another device" and shows a code), remove, "Make this the main device" after a lost phone, "Keep this phone as main".
- **money** (ADR 0027): the balance is the ledger's; **Send** scans the code on the other person's Receive screen (people paid before are listed) and this device's key signs the payment; **Receive** shows the code and says when the payment has come; birthday Capita are claimed when the app opens. **Birthday reminder** (`native/reminder.js`): in the Android and iPhone shells, after "Allow notifications", the phone itself schedules one local notification for 10:00 on the next birthday (only if the verification still holds then; no push server, no Google service, no age or amount in the text). Browsers cannot schedule one. The history is what this device did and saw.
`tests/chain-smoke.mjs` runs the device and money calls against the real chain in CI.

**Checking the chain itself (light client, ADR 0033):** give a chain description (`….json`, a raw chain spec whose `bootNodes` the device can reach – for a browser a `/ws` address) as the chain address instead of `http://HOST:9944`. The app then runs smoldot (`chain/light.js`; `npm run web` copies its browser build to `vendor/smoldot/`) and believes no node: headers, GRANDPA finality and storage proofs are checked on the device. A node for it listens on WebSocket too: `capita-node … --listen-addr /ip4/0.0.0.0/tcp/30334/ws`; the description: `capita-node build-spec --chain dev --raw` with that address and the node's peer id in `bootNodes`. `tests/light-smoke.mjs` checks it against a real node in CI.

## Android shell (ADR 0023, ADR 0024)
The same files, wrapped by Capacitor (`android/`), plus five native pieces (ADR 0023, ADR 0024, ADR 0150, ADR 0195): what carries bytes to the card of somebody without a phone (`CapitaCardPlugin`; `native/card.js`), the chip reader (`CapitaChipPlugin`, JMRTD – PACE/BAC, chip authentication, active authentication with the service's chip nonce), the money key in the phone's security chip (`CapitaKeyPlugin`: P-256 in StrongBox or the trusted environment, each signature confirmed by fingerprint, face or screen lock; `chain/keys.js` `createHardwareKey`, `hardwareProof`), and the phone check (`CapitaPhonePlugin`: a fresh session key whose attestation carries the service's nonce; `native/phone.js`), and the network part for direct ways to other phones (`CapitaNetPlugin`, Rust library `crates/capita-phone-net`, built by `scripts/build-phone-net.sh android`, which needs the NDK; without it the app uses relays only; `native/net.js`). Passkeys still work inside the shell, for accounts that started in a browser. CI builds the APK (`android` job) and, on `main`, puts it on the pre-release `android-alpha`. Local build (needs the Android SDK): `npm ci && npm run android && cd android && ./gradlew assembleDebug`.

Signed with a **public development key** (`android/dev-signing.jks`, password `capita-development`): anybody can sign an APK the site trusts – test money only. Its fingerprint stands in `well-known/assetlinks.json` (served as `/.well-known/assetlinks.json`) and as origin `android:apk-key-hash:tBJj4apsvlOD17ABfX121JoOTV102WbBwb8DU1HhcO4` on the test chains. A release key replaces both before real use.

`npm run web` copies what the app ships into `www/` – for the shell and for GitHub Pages (`.github/workflows/pages.yml`).

## iPhone shell (ADR 0024)
The same files in `ios/` (Capacitor, Swift Package Manager), with the five native pieces of the Android shell under the same names and calls, in the local package `plugins/capita-ios` (`npm run ios` links it): `CapitaKeyPlugin` – the money key in the Secure Enclave (P-256, each use confirmed by Face ID, Touch ID or the code; DER signatures like Android); `CapitaPhonePlugin` – App Attest: a fresh key per verification, certified for SHA-256 of the service's nonce, then an assertion over the request digest; `CapitaChipPlugin` – Core NFC with NFCPassportReader 3.0.0 (MIT): PACE or BAC, chip authentication, active authentication with the service's chip nonce. iPhones open a chip only with document number and dates, not with the card access number (`no-can`). `CapitaCardPlugin` – the card of somebody without a phone; an iPhone opens only card programs named in `Info.plist`. `CapitaNetPlugin` – the network part as on Android (`scripts/build-phone-net.sh ios`, on a Mac). Entitlements in `ios/App/App/App.entitlements` (NFC tags, App Attest).
CI builds it for the simulator, unsigned (`ios` job, macOS). Running it on an iPhone, App Attest and the NFC entitlement need an Apple developer team (owner, after the e.V.); then the team id goes into the identity service's `apple_app_ids` (`TEAMID.com.capitamoney.app`). Local build (a Mac with Xcode): `npm ci && npm run ios && open ios/App/App.xcodeproj`.

Alpha only: the shell allows plain-http requests (`android.allowMixedContent`), so that the app reaches the test chain and the identity service on a computer in the same network (creationHub). Before real use: both behind TLS, the setting off.
