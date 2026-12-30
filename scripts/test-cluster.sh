#!/bin/sh
# Creates a throwaway Kubernetes cluster on this machine, with a made-up shop
# in it, for the tests in crates/consolier-connectors/tests/kubernetes_cluster.rs.
# Needs kind, kubectl and docker.
#
#   scripts/test-cluster.sh DIR      # writes DIR/admin.yaml and DIR/visitor.yaml
#   kind delete cluster --name consolier-test
#
# Every command names the kubeconfig of the new cluster, so ~/.kube/config is
# neither read nor changed.
set -eu

DIR=${1:?usage: test-cluster.sh DIR}
SHOP=$(dirname "$0")/../crates/consolier-connectors/tests/cluster/shop.yaml
ADMIN=$DIR/admin.yaml
VISITOR=$DIR/visitor.yaml
mkdir -p "$DIR"

# Fails when the cluster exists already.
kind create cluster --name consolier-test --kubeconfig "$ADMIN" --wait 120s

admin() { kubectl --kubeconfig "$ADMIN" --namespace shop "$@"; }
# Without a namespace: the shop's objects name their own, and there are two.
kubectl --kubeconfig "$ADMIN" apply -f "$SHOP"
admin wait deployment/web --for=condition=Available --timeout=120s
admin wait pod -l app=worker --timeout=120s \
  --for=jsonpath='{.status.containerStatuses[0].state.waiting.reason}'=CrashLoopBackOff
admin wait pod/stuck --timeout=60s \
  --for=jsonpath='{.status.containerStatuses[0].state.waiting.reason}'=ErrImageNeverPull

# The same cluster, seen by a user who may do nothing.
TOKEN=$(admin create token visitor --duration=2h)
cp "$ADMIN" "$VISITOR"
kubectl --kubeconfig "$VISITOR" config set-credentials visitor --token="$TOKEN"
kubectl --kubeconfig "$VISITOR" config set-context --current --user=visitor
