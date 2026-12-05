// Mochi's room: a tab with the room's picture where Mochi sleeps, works at the desk or waits at the door, the
// window shows the CI and the deploys as weather, the plant grows with the days in a row with an agent at work
// and the frames show the integrations' numbers. Reads only what the island already has: the pills' moods and the
// integrations' `integration` events. Ported from upstream Coucou (Mochi's room).
import { type Disposer, type IslandApi, type ModuleDef } from "../../core/moduleApi";
import { svg } from "../../kit/dom";
import { addDay, dayKey, frames, isNight, mochiState, plant, readPills, roomWeather, spot, streak, type IntegrationData } from "./logic";
import { buildRoomView, Room } from "./view";

/** A small house, the tab's icon. */
const HOUSE = "M12 3 3 10.5V21h6.5v-6h5v6H21V10.5L12 3z";

interface IntegrationUpdate { id: string; data: Record<string, unknown> | null; error: string | null }

function start(api: IslandApi): Disposer {
  const data: IntegrationData = {};
  const days = () => (api.settings<{ quartoDays: string[] }>().quartoDays ?? []).filter((d) => typeof d === "string");
  const update = () => {
    const now = new Date();
    const { busy, asker } = readPills(api.pills.all());
    // A day with an agent at work waters the plant (saved once a day).
    if (busy && !days().includes(dayKey(now))) void api.saveSettings({ quartoDays: addDay(days(), now) });
    const where = spot(asker !== null, busy);
    const run = streak(days(), now);
    Room.model = {
      spot: where, mochi: mochiState(where), weather: roomWeather(data), night: isNight(now.getHours()),
      plant: plant(run), streak: run, frames: frames(data, now), asker,
    };
  };
  const offs = [
    api.island.onChange(update),
    api.listen<IntegrationUpdate>("integration", (u) => {
      // An error keeps the last good numbers; a cleared key sends {} and empties the frame.
      if (u.error === null && u.data) data[u.id] = u.data;
      update();
    }),
    // The clock's day and night, and a frame's "today", move without any event.
    api.interval(update, 60_000, { whenVisible: true }),
  ];
  update();
  return () => {
    for (const off of offs) off();
    Room.model = null;
  };
}

export const quarto: ModuleDef = {
  id: "quarto",
  views: [{ name: "quarto", layout: { height: 320, botX: 0, botY: 0, botDiameter: 0, glow: false }, build: buildRoomView }],
  tabs: [{ view: "quarto", title: "Quarto", icon: () => svg(HOUSE, 13), order: 47 }],
  start,
};
