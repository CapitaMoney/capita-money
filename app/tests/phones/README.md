# Simulated phones

The `android` and `ios` checks only build the app. This walk starts it and uses it (task 2.67): in the Android emulator, in Apple's iPhone simulator, and as the web version in the engines of Safari (WebKit), Firefox and Chrome. The workflow is `.github/workflows/phones.yml`; its pictures lie beside each run as `pictures-…`.

It is **not a required check**. The iPhone part runs on `main` and by hand only (Actions → phones → Run workflow): Macs are few, and the required `ios` check needs them.

## What it does (`walk.mjs`, the same everywhere)
1. The first minutes as a person takes them: looking around, the age wheel, the rooms, something locked, address, code, name, gift, verifying (demo), receive, send, history.
2. The money screens with a ledger: joining the play network (`tests/play-network.mjs`), making the money key, opening the account, a balance that comes from there.
3. Every screen the app has, opened once. New features are in by themselves.

It fails when the app crashes or closes, an error stands in the console, a screen does not come, is empty, shows a name not filled in (`{app}`), `undefined` or `NaN`, or sticks out at the side. On Android also: the release app starts and stays up, the money key asks for the phone's lock, the back button leaves a screen and not the app.

## By hand
```
cd app && npm ci && npm run web
cd tests/phones && npm ci && npx playwright install --no-shell webkit firefox chromium
npm run browsers            # or: node browsers.mjs webkit
```
The pictures lie in `shots/`.

## What simulated phones cannot show
- **The passport chip:** no simulator has NFC. Reading a real document needs a real phone.
- **The camera and the face check:** the emulator films a drawn room, the iPhone simulator has no camera. The scan screen and the face check are not walked.
- **The security chip:** the emulator keeps its keys in software, the iPhone simulator imitates the Secure Enclave. On Android the question for the PIN is seen. **On the iPhone it is not:** the simulator refuses keys that ask for Face ID, so its build – no phone can run it – makes one that signs without asking. That the key cannot leave a real chip is seen on neither.
- **The phone check:** App Attest and Android's attested keys come from the maker's factory; a simulated phone has none, and the identity service rightly refuses it.
- **The market:** `market.mjs` sells and finds with the real module, relay and host (ADR 0182); nothing is paid there, purchases on the real chain code are `runtime/src/tests/market.rs`.
- **Direct connections:** the Android walk shows that the native network part (ADR 0150) starts and answers. Two phone apps with a direct way between them play in `chat.mjs apps`, in browsers with that part beside them. Neither shows mobile networks, a phone that sleeps, or battery.
- **Notifications at their hour, battery, a slow old phone, a weak network.** The emulator's web view is Chrome 124 of 2024, so what needs a newer one shows here; phones that never update may have older ones still.
- **Safari itself:** WebKit on Linux is Safari's engine, not Apple's build of it; the iPhone simulator has Apple's.
