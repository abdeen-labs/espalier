// The relay's Railway project, which `railway config apply` makes (README.md).

import { defineRailway, project, service, volume } from "railway/iac";

export default defineRailway(() => {
  const data = volume("relay-data", { sizeMB: 5000 });
  const relay = service("relay", {
    build: { builder: "DOCKERFILE", dockerfilePath: "Dockerfile" },
    healthcheck: "/health",
    volumeMounts: { "/data": data },
    deploy: {
      // Time for SIGTERM's shutdown before SIGKILL.
      drainingSeconds: 10,
      restartPolicyType: "ALWAYS",
    },
  });
  return project("espalier-relay", {
    // The APNs key and the limits are set in Railway, not here.
    variables: { managed: false },
    resources: [relay, data],
  });
});
