# One environment's report as the api keeps it: so many Deployments of two
# pods each, with what they ask for and no use, as a stored report has none.
#
#   jq -n --argjson deployments 40 -f measure-report.jq

def pod($deployment; $place):
  {
    name: "app-\($deployment)-p\($place)", phase: "Running", ready: true, current: true, restarts: 0,
    createdAt: "2026-12-01T10:00:00Z", startedAt: "2026-12-01T10:00:05Z", version: "2.3.1",
    resources: {
      cpu: { request: 250, limit: 1000 },
      memory: { request: 250000000, limit: 500000000 },
      disk: { request: 100000000, limit: 200000000, volume: 10000000000 }
    }
  };

def workload($deployment):
  {
    kind: "Deployment", name: "app-\($deployment)", path: "shop-product/app-\($deployment)/deployment.yaml",
    project: "app-\($deployment)", version: "2.3.1", found: true, createdAt: "2026-11-01T10:00:00Z",
    replicas: { desired: 2, current: 2, updated: 2, ready: 2, available: 2 }, settled: true,
    services: [{ name: "app-\($deployment)", ports: [{ port: 80, name: "http", result: "connected" }] }],
    pods: [pod($deployment; 0), pod($deployment; 1)]
  };

{
  apiVersion: "kaptain.org/dashboard-report/1.4",
  environment: { name: "run-shop-test", kind: "environment", version: "1.8.0" },
  agent: { version: "1.5", samplePeriodSeconds: 60, retentionDays: 21 },
  observedAt: "2026-12-13T00:00:00Z",
  deploy: { state: "stable", version: "1.8.0", finishedVersion: "1.8.0", finishedAt: "2026-12-09T14:09:40Z" },
  units: [{
    kind: "product", name: "shop-product", shortName: "shop", version: "1.4.3",
    workloads: [range(0; $deployments) | workload(.)]
  }]
}
