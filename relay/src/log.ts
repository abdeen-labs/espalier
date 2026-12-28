// One JSON object a line, which Railway reads the level and fields from.
// Nothing here may be a token, a device token, sealed bytes, an IP address,
// or a whole channel ID: name a channel with `short`.

type Fields = Record<string, string | number | boolean | undefined>;

function write(level: "info" | "warn" | "error", message: string, fields: Fields) {
  console.log(JSON.stringify({ level, message, ...fields }));
}

let isQuiet = false;

export const log = {
  /** Silences the log, for tests. */
  quiet() {
    isQuiet = true;
  },
  info(message: string, fields: Fields = {}) {
    if (!isQuiet) write("info", message, fields);
  },
  warn(message: string, fields: Fields = {}) {
    if (!isQuiet) write("warn", message, fields);
  },
  error(message: string, fields: Fields = {}) {
    if (!isQuiet) write("error", message, fields);
  },
};

/** Enough of a channel's ID to follow it through the log. */
export function short(channel: string): string {
  return channel.slice(0, 5);
}

/** What kind of error it was, without its message, which can hold anything. */
export function errorName(error: unknown): string {
  if (error instanceof Error) {
    return (error as Error & { code?: string }).code ?? error.name;
  }
  return typeof error;
}
