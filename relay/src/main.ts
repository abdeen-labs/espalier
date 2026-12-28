import { readConfig } from "./config.ts";
import { log } from "./log.ts";
import { Relay } from "./relay.ts";

const config = readConfig(process.env);
const relay = new Relay(config);
log.info("The relay is up", { port: relay.port, pushes: config.apns !== undefined });

for (const signal of ["SIGTERM", "SIGINT"] as const) {
  process.once(signal, async () => {
    log.info("Stopping");
    await relay.stop();
    process.exit(0);
  });
}
