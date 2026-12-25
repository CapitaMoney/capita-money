// SPDX-License-Identifier: AGPL-3.0-only
// The doors into the app (2discuss AD, task 2.90, ADR 0180): the same app
// behind each, another first sentence, picture and first screen. A door is a
// file, doors/<id>.json, named in doors/list.js:
//   on        whether it can be used
//   name, sentence   what people read (English; German in lang/de.json)
//   picture   one of core/rooms.js PICTURES, or null: the app's letter
//   first     the screen a new person lands on, or null: RULES.startFirst
//   tour      screens in the order the tour shows them (task 2.16)
//   hidden    rooms the bar leaves out
// The door comes with the link of a website (?door=merchants) and is kept
// ("core.door"); without one it is RULES.door. Changed under You → Other ways in.
import { RULES } from "./rules.js";
import { PICTURES } from "./rooms.js";
import { DOORS } from "../doors/list.js";

const KEYS = ["first", "hidden", "id", "name", "on", "picture", "sentence", "tour"];

/** Throws with a plain reason if `d` is no door of the name `id`. */
export function checkDoor(d, id) {
  const no = (why) => { throw new Error(`door ${id}: ${why}`); };
  if (!d || d.id !== id) no("its id is not the name of its file");
  if (Object.keys(d).sort().join() !== KEYS.join()) no(`has other fields than ${KEYS.join(", ")}`);
  if (typeof d.on !== "boolean") no('"on" is true or false');
  for (const k of ["name", "sentence"]) if (typeof d[k] !== "string" || !d[k]) no(`no ${k}`);
  if (d.picture !== null && !Object.hasOwn(PICTURES, d.picture)) no(`no picture "${d.picture}"`);
  if (d.first !== null && typeof d.first !== "string") no("first is a screen or null");
  if (!Array.isArray(d.tour)) no("tour is a list of screens");
  if (!Array.isArray(d.hidden) || !d.hidden.every((r) => RULES.rooms.includes(r) && r !== "money" && r !== "you")) no("hides only rooms, never Money or You");
  return d;
}

/** One door, read from its file; null when it is not there or not right. */
export async function readDoor(id) {
  if (!DOORS.includes(id)) return null;
  try {
    const r = await fetch(new URL(`../doors/${id}.json`, import.meta.url));
    if (!r.ok) throw new Error(String(r.status));
    return checkDoor(await r.json(), id);
  } catch (e) {
    console.warn(`door ${id} not loaded`, e);
    return null;
  }
}

/** The door of this device: the one of the link, else the one kept, else the standard one. */
export async function theDoor(store) {
  const q = new URLSearchParams(location.search), asked = q.get("door");
  if (asked !== null) {
    if (DOORS.includes(asked)) store.set("door", asked);
    q.delete("door");
    const rest = q.toString();
    history.replaceState(null, "", location.pathname + (rest ? `?${rest}` : "") + location.hash);
  }
  const door = await readDoor(store.get("door") ?? RULES.door);
  return door?.on ? door : readDoor(RULES.door);
}

/** Every door that can be used, in the order of the list. */
export const openDoors = async () => (await Promise.all(DOORS.map(readDoor))).filter((d) => d?.on);
