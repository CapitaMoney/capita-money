// SPDX-License-Identifier: AGPL-3.0-only
// The event bus (ADR 0034 point 5): how features hear the core and each
// other without reaching into each other's code. A name is "<owner>.<what>":
// "core." for the core's events (CORE_EVENTS), "<feature>." for those a
// feature defines. A feature hears and sends only the names its manifest
// declares (`events.on`, `events.emit`); no listener is no error – a
// feature that is switched off simply does not answer.

/** What the core says. */
export const CORE_EVENTS = Object.freeze([
  "core.account.created", // { name } – a new account on this device (also when a device joins one)
  "core.account.renamed", // { name }
  "core.account.gone", // the account was forgotten on this device (the demo starts again)
  "core.network.left", // the network, this device's key and account were forgotten
  "core.key.ready", // this device's key was made and its account opened
  "core.screen.welcome", // a core screen is shown: features paint their parts of it
  "core.screen.home",
  "core.screen.you",
  "core.screen.settings",
  "core.look", // time to look what is new: the app opens or comes back, Money or the news are shown. No other timer.
]);

export const EVENT = /^[a-z][a-z0-9-]*(\.[a-z][a-z0-9-]*)+$/;

export function bus() {
  const heard = new Map();
  return {
    /** `fn(data)` on every `name`; answers a function that stops it. */
    on(name, fn) {
      if (!heard.has(name)) heard.set(name, new Set());
      heard.get(name).add(fn);
      return () => heard.get(name)?.delete(fn);
    },
    /**
     * Calls every listener of `name` at once (in the order they came) and
     * answers their answers, in a promise. One that throws makes the promise
     * fail – the sender says what went wrong – the others still run.
     */
    emit(name, data) {
      const answers = [];
      for (const fn of [...(heard.get(name) ?? [])]) {
        try { answers.push(fn(data)); } catch (e) { answers.push(Promise.reject(e)); }
      }
      return Promise.all(answers);
    },
  };
}

/** The bus as one feature sees it: only the names its manifest declares. */
export function scopedBus(b, id, events = {}) {
  const on = new Set(events.on ?? []);
  const emit = new Set(events.emit ?? []);
  return Object.freeze({
    on(name, fn) {
      if (!on.has(name)) throw new Error(`${id} does not declare that it hears ${name}`);
      return b.on(name, fn);
    },
    emit(name, data) {
      if (!emit.has(name)) throw new Error(`${id} does not declare that it sends ${name}`);
      return b.emit(name, data);
    },
  });
}
