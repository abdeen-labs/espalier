// The pushes the relay sends. The iPhone decrypts what one carries; the text
// here is only what shows if it can't (docs/RELAY.md).

import { createHash } from "node:crypto";
import type { Notification } from "./apns.ts";

export const activityEvents = ["start", "update", "end"] as const;
export type ActivityEvent = (typeof activityEvents)[number];

/** The most characters in what a push carries: Apple takes 4 KB in all. */
export const sealedLimit = 4096;
/** The most bytes in a collapse ID, which is Apple's limit. */
export const collapseLimit = 64;

const minute = 60;
const hour = 60 * minute;

export function alertNotification(sealed: string, collapse: string): Notification {
  return {
    type: "alert",
    priority: 10,
    lifetime: 24 * hour,
    collapse: collapseID(collapse),
    payload: {
      aps: {
        alert: { title: "Espalier", body: "Something changed on your Mac." },
        sound: "default",
        "mutable-content": 1,
      },
      sealed,
    },
  };
}

/** @param time - Now, in Unix seconds. */
export function activityNotification(event: ActivityEvent, sealed: string, time: number): Notification {
  const aps = { timestamp: time, event, "content-state": { sealed } };
  // The system shows an activity as out of date when the Mac hasn't said
  // anything for this long.
  const staleDate = { "stale-date": time + 30 * minute };
  switch (event) {
    case "start":
      return {
        type: "liveactivity",
        priority: 10,
        lifetime: hour,
        payload: {
          aps: {
            ...aps,
            ...staleDate,
            "attributes-type": "WorkActivityAttributes",
            attributes: {},
            // Has iOS make the token that updates this activity.
            "input-push-token": 1,
            // Starting an activity takes an alert.
            alert: { title: "Espalier", body: "Active changes on your Mac." },
          },
        },
      };
    case "update":
      // Priority 5 doesn't count toward the hourly budget iOS gives an app.
      return { type: "liveactivity", priority: 5, lifetime: hour, payload: { aps: { ...aps, ...staleDate } } };
    case "end":
      return {
        type: "liveactivity",
        priority: 10,
        // The longest that an activity runs.
        lifetime: 8 * hour,
        // It goes at once, so one that starts next isn't shown beside it.
        payload: { aps: { ...aps, "dismissal-date": time } },
      };
  }
}

/** What a header can't carry becomes its hash, which collapses the same way. */
function collapseID(collapse: string): string | undefined {
  if (!collapse) {
    return undefined;
  }
  return /^[\x21-\x7e]+$/.test(collapse) ? collapse : createHash("sha256").update(collapse).digest("hex");
}
