// SPDX-License-Identifier: AGPL-3.0-only
// The rooms of the app (task 2.90, ADR 0180): every screen is in one, every
// room has one front screen, and the bar leads there. Without a screen, so
// tests run it as the app does.
//
// A screen's room stands in its feature's manifest (loader.js): one of
// `RULES.rooms`, STAY (it comes in front of the room one is in: the camera,
// the news) or null (before the rooms: the first minute, no bar).
import { RULES } from "./rules.js";

export const STAY = "*";
export const isRoom = (id) => id === null || id === STAY || RULES.rooms.includes(id);

/** Small line drawings, 24 × 24, drawn with the colour of the words beside them. */
export const PICTURES = Object.freeze({
  money: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18Zm0 4a5 5 0 1 0 0 10 5 5 0 0 0 0-10Z",
  market: "M4 9h16l-1.4 11H5.4L4 9Zm4 0a4 4 0 0 1 8 0",
  talk: "M4 5h16v11h-8l-5 4v-4H4V5Z",
  vote: "M4 12h16v8H4v-8Zm4 0 1-8h6l1 8M10 15.5h4",
  you: "M12 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8ZM4.5 20.5c.8-4 3.8-6 7.5-6s6.7 2 7.5 6",
  news: "M6 17V11a6 6 0 0 1 12 0v6l1.5 1.5h-15L6 17Zm4 4h4M12 3v2",
  gift: "M4 9h16v4H4V9Zm1 4h14v8H5v-8Zm7-4v12M12 9C8 9 7 4 9.5 4 11.5 4 12 7 12 9c0-2 .5-5 2.5-5C17 4 16 9 12 9Z",
  numbers: "M4 20h16M7 20v-7M12 20V5M17 20V10",
});

/**
 * The rooms there are, in the order of the bar: { id, front }. `screens` as
 * loader.js puts them together (id → { room, front }); a room nobody gives a
 * front screen is left out, and so are those a door hides.
 */
export function roomsOf(screens, hidden = []) {
  const fronts = new Map();
  for (const [id, s] of screens) if (s.front) fronts.set(s.room, id);
  return RULES.rooms.filter((id) => fronts.has(id) && !hidden.includes(id)).map((id) => ({ id, front: fronts.get(id) }));
}

/** The room of screen `id` when the person comes from `room`; null = no bar. */
export function roomOf(screens, id, room) {
  const own = screens.get(id)?.room ?? null;
  return own === STAY ? room ?? RULES.startMember : own;
}

/**
 * Where a new person lands: the screen the door names, if it is there and
 * has something in it, else the first room of `RULES.startFirst` that has.
 * `filled(room)` answers whether anything is in it.
 */
export function firstScreen(screens, rooms, door, filled) {
  const wanted = screens.get(door?.first);
  if (wanted && filled(wanted.room)) return door.first;
  for (const id of RULES.startFirst) {
    const room = rooms.find((r) => r.id === id);
    if (room && filled(id)) return room.front;
  }
  return "home";
}

/** Where a row of the lists belongs: the room it names, or You when that room is not there. */
export const roomForRow = (rooms, id) => (rooms.some((r) => r.id === id) ? id : "you");
