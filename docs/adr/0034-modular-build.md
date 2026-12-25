# ADR 0034 – Modular build: namespaced rule values, swappable formulas, plugin-ready features

Status: decided by the owner on 2026-11-28 (rules diary, top block "Build rule modular"). Applies to all new code from now on. Existing code is brought in line when it is next changed (no big-bang rewrite), except the app split in point 5, which is a task of its own. Point 5 built on 2026-11-29 (see "Built: the app split" below).

## Context
The owner, 2026-11-28: „We have to build everything modular, because all the rules in "make capita real" are not set yet, and it may well be that we have to tweak some factors while the overage building is valuable to do now. Work with global variables, namespaces so that the variables won't interfere, and exchangable modules as much as you can.“ Second reason: „in case this app becomes too large we possibly could build it as plugins to load into a smaller app.“

Where the code stands:
- Rule values already live in `rules/alpha.toml`, grouped by module (`issuance.*`, `identity.*`, `door.*`, `spam.*`, `chat.*`, `goods.*` …) and read by `crates/capita-rulefile`; `params_version` +1 when a running chain shall enact a change.
- The rules themselves are in `crates/capita-core` (no_std, no I/O, all numbers as config).
- One crate, pallet or service per feature (`pallets/capita`, `door`, `keys`, `quota`, `writers` …; `services/issuer`, `door`, `face`).
- The app is one bundle: `app/app.js` imports `logic.js`, `money.js`, `device.js` and `screens.js` statically. Features cannot be left out or loaded on their own.

The open make-capita-real topics (payout amount, backing measure, release rate, distribution of the pot, referral reward) will keep changing for a while. Building them as fixed code would mean rebuilding with each owner answer.

## Decision
1. **Rule values: global, namespaced, read-only.** Every number, factor, period, threshold or switch that a rule might change lives in `rules/*.toml`: one global place that every module and every reader can see. Each value sits under the namespace of the module that owns it, `<module>.<name>` (for example `issuance.age.per_year`, `goods.ban_months`). A new module gets its own top-level namespace; a namespace belongs to exactly one module. Code never hard-codes such a value; constants in code are only for protocol facts (hash lengths, key formats). A module reads only its own namespace, through its own typed config struct. If it needs another module's value, it gets it through that module's interface, never by reading the other namespace. Values are read-only at run time: "global" means visible in one file, not shared variables that code can change. On the chain, values enter as parameters stamped with `params_version`; changing a value means editing the file (and raising `params_version` when the running chain shall enact it), not changing code. Tests and the rule check (`tools/rule-check`) read the same file.
2. **Swappable formulas where a rule is still open.** Where a rule is not settled, its formula sits behind one interface (a trait in `capita-core`). Each version of the formula is one implementation with its own name, and the rule file picks one: `<module>.policy = "<name>"`. A new idea is a new implementation next to the old one, switched on in the file. Old implementations stay as long as chain state or history needs them. Tests run every implementation against the same cases, so versions can be compared.
3. **One public door per module.** Each crate, pallet, service and app feature has one public interface; other modules use only that, never its internals or its storage. No dependency cycles. Outside services (identity checks, payments, messaging, storage) are adapters behind an interface, so one can be replaced by another. `capita-core` stays pure.
4. **Chain: one pallet per feature.** A pallet's calls, storage, events and errors stay inside it; the runtime puts pallets together. Needs between pallets go through a trait in the pallet's `Config` (for example "is this account a verified person?"), not through another pallet's storage. A lighter runtime may leave a pallet out.
5. **App: core plus feature modules (plugin-ready).** The core is the shell, keys, chain connection (light client), navigation, settings, texts and an event bus. Each feature (wallet, verify, devices, helper, chat, goods/market, voting, statistics …) lives in `app/features/<name>/` with one entry module that exports a manifest: `id`, screens, settings entries, the rule namespaces it reads and the core services it uses. The core loads the features named in one list. A feature talks to the core through its services and events, never to another feature's internals. Stored data and settings keys are prefixed with the feature id (`<feature>.<key>`) so features never overwrite each other. Turning a feature off means taking it off the list. Later the list can load features on demand (`import()`) or from separate packages into a smaller core app: that is the plugin path.
6. **Review check on every pull request:** a new tunable value goes into the rule file under its module's namespace; a new feature is its own module or folder; nothing reaches into another module's internals; an open rule sits behind a swappable interface.

## Consequences
- Most changes coming out of make-capita-real become edits to the rule file, so building can go on before those rules settle.
- Features can be shipped, left out, or later split off as plugins.
- A little more code (interfaces, manifests) and one more step of indirection. Keep it plain: no plugin framework, no dependency injection library. A trait, a manifest object and a list are enough.
- Open tasks this creates (P04 `2do.md`): split the existing app into `app/features/` (point 5); move the formulas of the open make-capita-real rules behind named interfaces in `capita-core` (point 2; payout schedule first). The secret-ballot build (stage 2) follows this ADR from the start.

## Built: the app split (point 5, 2026-11-29)
- **Core** (`app/core/`): the shell and its screens (welcome, name, home, settings, scan), navigation, the account's name, toast, storage, the event bus, words, the code scanner and the device on the chain (`core/device.js` with the light client). `app/chain/` (codecs) and `app/native/` (the phone's plugins) are core libraries a feature may import; `vendor/` too.
- **Features** (`app/features/list.js`): `wallet` (money, demo, the first-minute gift and the verified moment), `verify`, `devices`, `helper`, `network` (the test network screen), `voting`. Chat, goods/market and statistics have no screens yet; each comes as its own folder when built.
- **Contract** (`core/loader.js`): `index.js` exports `manifest`, `html`, `parts` and `install(core)`. The manifest names the screens (with whether they need an account), a start screen, home and settings buttons (since [ADR 0180](0180-app-shell.md): the room of its screens and rows on the front screens of the rooms), the slots of core screens it fills (`data-slot` in `index.html`, `display: contents`, so the screens look as before), the rule namespaces it follows, the core services it uses and the events it hears and sends. The core hands a feature only the services named (`device.*` one by one) and a bus that refuses undeclared events; a feature that fails a check or throws in `install` is left out, the others load.
- **Between features** only events: `verify.done` (verify → wallet books the age in Capita; an answer `false` = the demo cannot pay), `verify.for` (helper → verify: check someone else's document), `devices.link` (helper → devices: a new device's code). A request nobody hears is said plainly ("This app cannot …").
- **Storage**: keys `core.*` and `<feature>.*`. Moved once (`core/store.js`, marker `core.layout = 2`): `capita-device-v1` → `core.device`, `capita-proto-v1` → `wallet.demo` (and its name → `core.account`), `capita-money-v1` → `wallet.book`, `capita-proto-offset` → `wallet.offset`. A new key already there wins; the old one goes only once the new one holds a value. The browser key in IndexedDB (`capita`/`keys`/`device`) stays where it is: the core owns it.
- **Tests** (`app/tests/features.test.mjs`): every manifest; the whole list gives the same 23 screens as before; every id once, every `data-go` leads to a screen; each feature switched off in turn – its screens, buttons and parts go, nothing else; features import only their own files and core libraries; the scoped services and bus; the rule namespaces exist in `rules/alpha.toml`; the key move; `sw.js` caches every module. Checked by hand in a browser: demo and play network (`tests/play-network.mjs`), a test user's old data, a list with three features.
- **Not yet**: loading on demand from separate packages (the plugin path) – the list already loads each feature with `import()`. Look: `app.css` stays the core's (shared classes), a feature may bring its own sheet (`voting.css`). Texts: words for errors are a core service (`ui.plain`); each screen's own words stay with its feature.

## App size (task 2.43, owner O115/O119, measured 2026-12-20)
O119: build modular, ship as one app; measure the size, then decide per module whether its code loads on demand. `npm run size` (app/scripts/size.mjs, after `npm run web`; also in CI, job app) splits every shipped file by module into the **shell** – what `sw.js` caches when the app is installed, so what every phone downloads – and **on demand** – shipped, fetched only when a screen needs it. Gzip = what a web server sends.

| module | shell | shell gzip | on demand | on demand gzip |
|---|---|---|---|---|
| look | 307 KB | 245 KB | 164 KB | 162 KB |
| core | 401 KB | 111 KB | 57 KB | 47 KB |
| feature wallet | 62 KB | 21 KB | 0 KB | 0 KB |
| feature voting | 34 KB | 12 KB | 1834 KB | 1204 KB |
| phone (native) | 23 KB | 10 KB | 0 KB | 0 KB |
| feature verify | 15 KB | 5 KB | 0 KB | 0 KB |
| feature devices | 11 KB | 4 KB | 0 KB | 0 KB |
| feature kudos | 5 KB | 2 KB | 0 KB | 0 KB |
| feature network | 4 KB | 1 KB | 0 KB | 0 KB |
| feature helper | 3 KB | 1 KB | 0 KB | 0 KB |
| light client | 0 KB | 0 KB | 3290 KB | 2416 KB |
| **all** | 864 KB | 413 KB | 5344 KB | 3829 KB |


Not in the table: the face check's module and models (≈ 11 MB), fetched by `native/ondevice.js` only when a check is made. The Android and iPhone packages carry all of `www/` (≈ 6.2 MB raw) either way.

**Decision (Claude, reversible, root CLAUDE.md Work 8):** no on-demand code per feature now. The features' start code together weighs ≈ 46 KB gzip in a 413 KB shell; splitting it would save little and add a second loading path to test. The heavy parts already come on demand: light client 2.4 MB, ballot module and key 1.2 MB, face models. The biggest shell part is the look (letters, paper and steel textures: 245 KB gzip) – the first place to cut if the shell grows. Play feature modules or separate small apps (F-Droid/APK) stay unneeded while one app is this small.
**Guard:** CI fails when the shell passes 1 MB gzip (`SHELL_BUDGET`). Look again when a single feature's shell share passes 100 KB gzip, or when glasnost, forum or market (the sub-apps of O115) arrive; their code then goes behind `import()` like the light client, and their own votes stay separate (O115).
