# Gallery

What consolier can look like. Each of these is a directory of YAML files that
you can open, copy and change. [Quickstart](QUICKSTART.md) says how to install
consolier.

## A service with a problem

![The orders screen with three red checks. The worker's logs are opened, the
worker is restarted, and the checks turn green.](images/orders.gif)

Orders are slow, and one screen shows why: checks, charts and pods, with the
logs and the restart one key away. The data is made up, so you need nothing else
to try it. (Half a minute of waiting is cut out of the clip.)

```sh
git clone https://github.com/ekiourk/consolier
consolier --deck consolier/decks/orders
```

[Its files](https://github.com/ekiourk/consolier/tree/master/decks/orders)

## A tour of everything

![The dashboard of a made-up shop: three checks, a table of services with their
state, age and memory, the details of the selected one, and a log.](images/demo.png)

Every widget, input type and outcome, with made-up data. It is part of the
program, so it opens anywhere.

```sh
consolier demo
```

To change it, make a copy:

```sh
consolier deck new tour --template demo
```

[Its files](https://github.com/ekiourk/consolier/tree/master/decks/demo)

## A service in Kubernetes

![Four pods of a service, one of which keeps crashing: two red checks, its details,
its deployment without a ready copy, and two recent warnings.](images/kubernetes.png)

One service in your cluster: whether its pods and deployments are healthy, the
details of the selected pod, and recent warnings. `l` shows a pod's logs, and
`x` restarts a deployment after asking.

```sh
consolier deck new shop --template kubernetes
```

Fill in the three settings at the top of `shop/deck.yaml`: the context, the
namespace, and the label of your pods and deployments. Then open it. The restart
needs `kubectl`.

```sh
consolier --deck shop
```

[Its files](https://github.com/ekiourk/consolier/tree/master/decks/kubernetes)

## A website behind Cloudflare

![A website's requests and errors by hour, the pages that fail, and a red check:
more than 1% of the last hour's requests ended in an
error.](images/cloudflare.png)

Whether a website is healthy, as Cloudflare sees it: requests and errors of the
last day, and the pages that fail. `x` clears the cache after asking. A second
view lists the DNS records.

```sh
consolier deck new edge --template cloudflare
```

It needs Cloudflare's `cf` command, and uses its login: run `cf auth login` once.
Fill in the id of your domain in `edge/deck.yaml`; `cf zones list` shows it. If
your login has several accounts, fill in the account too. Then open it.

```sh
consolier --deck edge
```

[Its files](https://github.com/ekiourk/consolier/tree/master/decks/cloudflare)

## A Linux machine

![A table of systemd units with a failed backup, its details, and the journal that
says why: the disk is full.](images/linux-host.png)

The systemd units of a machine with actions to restart and stop them, and its
disks, network, updates and journal. It needs a Linux machine with systemd.

```sh
consolier deck new host --template linux-host
consolier --deck host
```

[Its files](https://github.com/ekiourk/consolier/tree/master/decks/linux-host)
