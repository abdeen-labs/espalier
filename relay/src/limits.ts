// Counts what each key (an IP address, a side of a channel) uses in a fixed
// window of time. Counts are in memory: a restart clears them.

export class Limiter {
  private readonly windows = new Map<string, { ends: number; used: number }>();

  constructor(
    private readonly limit: number,
    /** In milliseconds. */
    private readonly length: number,
    private readonly now: () => number,
  ) {}

  /** Whether `key` has nothing left. */
  isSpent(key: string): boolean {
    return this.used(key) >= this.limit;
  }

  /** Counts `amount`, and returns whether it was within the limit. */
  take(key: string, amount = 1): boolean {
    const used = this.used(key) + amount;
    const window = this.windows.get(key);
    if (window) {
      window.used = used;
    } else {
      this.windows.set(key, { ends: this.now() + this.length, used });
    }
    return used <= this.limit;
  }

  /** Forgets the windows that ended. */
  prune() {
    for (const [key, window] of this.windows) {
      if (window.ends <= this.now()) {
        this.windows.delete(key);
      }
    }
  }

  private used(key: string): number {
    const window = this.windows.get(key);
    if (window && window.ends <= this.now()) {
      this.windows.delete(key);
      return 0;
    }
    return window?.used ?? 0;
  }
}

/** What an IP address is counted as: an IPv6 address by its /64, the least that one customer has. */
export function addressKey(address: string): string {
  if (!address.includes(":")) {
    return address;
  }
  const mapped = address.match(/^::ffff:(\d+\.\d+\.\d+\.\d+)$/i);
  if (mapped?.[1]) {
    return mapped[1];
  }
  const [head = "", tail] = address.toLowerCase().split("::");
  const groups = head ? head.split(":") : [];
  if (tail !== undefined) {
    const after = tail ? tail.split(":") : [];
    groups.push(...Array<string>(Math.max(0, 8 - groups.length - after.length)).fill("0"), ...after);
  }
  return groups
    .slice(0, 4)
    .map((group) => group.replace(/^0+(?=.)/, ""))
    .join(":");
}
