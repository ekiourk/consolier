#!/usr/bin/env python3
"""A made-up Kubernetes cluster for the picture of the kubernetes deck.

Answers the few requests that the deck's view makes, on this computer only.
Writes a kubeconfig for the cluster to the file given as the argument, once it
is ready.
"""

import json
import os
import sys
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer

IMAGE = "registry.example.com/shop/orders-{}:{}"


def ago(**time):
    at = datetime.now(timezone.utc) - timedelta(**time)
    return at.strftime("%Y-%m-%dT%H:%M:%SZ")


def pod(name, node, ip, created, restarts=0, waiting=None):
    container = name.split("-")[1]
    state = {"waiting": {"reason": waiting}} if waiting else {"running": {}}
    status = {"name": container, "ready": not waiting, "restartCount": restarts, "state": state}
    return {
        "metadata": {"name": name, "creationTimestamp": created},
        "spec": {"nodeName": node, "containers": [{"name": container}]},
        "status": {"phase": "Running", "podIP": ip, "containerStatuses": [status]},
    }


def deployment(name, version, wanted, ready):
    image = IMAGE.format(name, version)
    return {
        "metadata": {"name": f"orders-{name}"},
        "spec": {"replicas": wanted, "template": {"spec": {"containers": [{"image": image}]}}},
        "status": {"readyReplicas": ready, "updatedReplicas": wanted},
    }


def warning(minutes, name, reason, message):
    return {
        "type": "Warning",
        "metadata": {"name": f"{name}.{minutes}", "creationTimestamp": ago(minutes=minutes)},
        "lastTimestamp": ago(minutes=minutes),
        "involvedObject": {"name": name},
        "reason": reason,
        "message": message,
    }


def pods():
    return [
        pod("orders-api-5d8b6-h4vzn", "node-1", "10.0.1.17", ago(days=3)),
        pod("orders-api-5d8b6-w9rlf", "node-2", "10.0.2.31", ago(days=3)),
        pod("orders-web-7c9fd-2kx8p", "node-1", "10.0.1.22", ago(hours=5)),
        pod("orders-worker-7f9c4-c8tqp", "node-3", "10.0.3.9", ago(minutes=48), 11, "CrashLoopBackOff"),
    ]


def deployments():
    return [
        deployment("api", "2.4.1", 2, 2),
        deployment("web", "1.9.0", 1, 1),
        deployment("worker", "2.5.0", 1, 0),
    ]


def warnings():
    worker = "orders-worker-7f9c4-c8tqp"
    return [
        warning(41, worker, "Unhealthy", "Readiness probe failed: connection refused"),
        warning(2, worker, "BackOff", "Back-off restarting failed container worker"),
    ]


def resources(version, *kinds):
    names = [
        {"name": kind.lower() + "s", "singularName": "", "namespaced": True, "kind": kind, "verbs": ["get", "list"]}
        for kind in kinds
    ]
    return {"kind": "APIResourceList", "apiVersion": "v1", "groupVersion": version, "resources": names}


def items(version, kind, found):
    return {"kind": f"{kind}List", "apiVersion": version, "metadata": {}, "items": found}


ANSWERS = {
    "/api/v1": lambda: resources("v1", "Pod", "Event"),
    "/apis/apps/v1": lambda: resources("apps/v1", "Deployment"),
    "/api/v1/namespaces/my-namespace/pods": lambda: items("v1", "Pod", pods()),
    "/api/v1/namespaces/my-namespace/events": lambda: items("v1", "Event", warnings()),
    "/apis/apps/v1/namespaces/my-namespace/deployments": lambda: items("apps/v1", "Deployment", deployments()),
}


class Cluster(BaseHTTPRequestHandler):
    def do_GET(self):
        answer = ANSWERS.get(self.path.split("?")[0])
        body = json.dumps(answer() if answer else {"kind": "Status", "code": 404}).encode()
        self.send_response(200 if answer else 404)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


server = HTTPServer(("127.0.0.1", 0), Cluster)
# The names are those of the deck before it is filled in.
config = {
    "apiVersion": "v1",
    "kind": "Config",
    "clusters": [{"name": "made-up", "cluster": {"server": f"http://127.0.0.1:{server.server_port}"}}],
    "users": [{"name": "nobody", "user": {}}],
    "contexts": [{"name": "my-cluster", "context": {"cluster": "made-up", "user": "nobody"}}],
}
with open(sys.argv[1] + ".new", "w") as file:
    json.dump(config, file)
os.rename(sys.argv[1] + ".new", sys.argv[1])
server.serve_forever()
