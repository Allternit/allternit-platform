// Package mesh wraps tailscale.com/tsnet behind a minimal, gomobile-friendly
// API so the Allternit iOS app can embed a userspace Tailscale node.
//
// gomobile constraints honored here: exported identifiers only, supported
// types only (string, bool, error), no channels, no generics.
package mesh

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"tailscale.com/tsnet"
)

// maxGetBody caps the response size returned by Get so a large tailnet
// response cannot blow up the app's memory.
const maxGetBody = 4 << 20 // 4 MiB

// Node is a single embedded tailnet node. Create it with NewNode, then call
// Start. A Node is not reusable after Close.
type Node struct {
	mu       sync.Mutex
	hostname string
	srv      *tsnet.Server
	proxy    *nodeProxy
	// extra holds the StartProxyFor proxies by target ("host:port"). They are
	// independent of proxy, which StartProxy replaces.
	extra   map[string]*nodeProxy
	srvLn   net.Listener
	srvPort int
	// srvDead is set when the ServeLocal listener stopped accepting on its
	// own (not via StopServe/Close): peers can no longer reach the phone even
	// though the node may still report running. Health reports it.
	srvDead bool

	// listen is the seam tests override to serve without a tailnet. When nil,
	// ServeLocal listens through the node's tsnet server.
	listen func(network, addr string) (net.Listener, error)
}

// nodeProxy is the loopback TCP proxy started by StartProxy: it accepts on
// 127.0.0.1 and dials its fixed tailnet target through the node's tsnet
// server.
type nodeProxy struct {
	target string
	ln     net.Listener
}

// NewNode creates a Node that will join the tailnet under the given hostname.
// The node is not started yet; call Start.
func NewNode(hostname string) *Node {
	return &Node{hostname: hostname}
}

// Start brings the node up on the tailnet and blocks until it is online or
// the attempt fails.
//
// controlURL is the coordination server (leave empty for the hosted Tailscale
// control plane, or pass a Headscale URL). authKey is a pre-auth key (or a
// Headscale pre-auth key). dataDir must be a writable, persistent directory
// inside the app's sandbox (e.g. Application Support/mesh); tsnet stores its
// node key and state there.
func (n *Node) Start(controlURL, authKey, dataDir string) error {
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.srv != nil {
		return errors.New("mesh: node already started")
	}
	if dataDir == "" {
		return errors.New("mesh: dataDir is required")
	}
	// tsnet still keeps local log state. On Android none of the places it
	// looks for is writable and it panics ("no safe place found to store log
	// state"), taking the whole app down; give it a directory inside dataDir.
	if os.Getenv("TS_LOGS_DIR") == "" {
		logsDir := filepath.Join(dataDir, "logs")
		if err := os.MkdirAll(logsDir, 0o700); err != nil {
			return fmt.Errorf("mesh: logs dir: %w", err)
		}
		os.Setenv("TS_LOGS_DIR", logsDir)
	}
	srv := &tsnet.Server{
		Dir:        dataDir,
		Hostname:   n.hostname,
		ControlURL: controlURL,
		AuthKey:    authKey,
		Ephemeral:  false,
		Logf:       func(string, ...any) {}, // stay quiet on iOS
	}
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	if _, err := srv.Up(ctx); err != nil {
		return err
	}
	n.srv = srv
	return nil
}

// MeshIP returns the node's tailnet IPv4 address (100.64.0.0/10 range), or
// an empty string if the node is not up.
func (n *Node) MeshIP() string {
	n.mu.Lock()
	srv := n.srv
	n.mu.Unlock()
	if srv == nil {
		return ""
	}
	lc, err := srv.LocalClient()
	if err != nil {
		return ""
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	st, err := lc.Status(ctx)
	if err != nil || st.Self == nil {
		return ""
	}
	for _, ip := range st.Self.TailscaleIPs {
		if ip.Is4() {
			return ip.String()
		}
	}
	return ""
}

// Get fetches an HTTP URL through the tailnet using this node's identity and
// returns the response body (capped at 4 MiB). Use it to reach tailnet-only
// services (e.g. http://other-node:8080/...).
func (n *Node) Get(url string) (string, error) {
	n.mu.Lock()
	srv := n.srv
	n.mu.Unlock()
	if srv == nil {
		return "", errors.New("mesh: node not started")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return "", err
	}
	resp, err := srv.HTTPClient().Do(req)
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxGetBody))
	if err != nil {
		return "", err
	}
	return string(body), nil
}

// State returns the node's coarse lifecycle state: "stopped", "starting",
// "needs_login" (the auth key was rejected or expired), "running", or
// "error:<short reason>". It never blocks for long; safe to poll from UI.
func (n *Node) State() string {
	n.mu.Lock()
	srv := n.srv
	n.mu.Unlock()
	if srv == nil {
		return "stopped"
	}
	lc, err := srv.LocalClient()
	if err != nil {
		return "error:" + shortReason(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	st, err := lc.Status(ctx)
	if err != nil {
		return "error:" + shortReason(err)
	}
	switch st.BackendState {
	case "Running":
		return "running"
	case "NeedsLogin", "NeedsMachineAuth":
		return "needs_login"
	case "Starting":
		return "starting"
	case "Stopped", "NoState":
		return "stopped"
	default:
		return "error:unexpected state " + string(st.BackendState)
	}
}

// shortReason flattens an error to a single short line for State().
func shortReason(err error) string {
	s := err.Error()
	if i := len(s); i > 120 {
		s = s[:120]
	}
	return s
}

// ServeLocal listens on the tailnet at :port and forwards every accepted
// connection to 127.0.0.1:localPort, bridging bytes both ways. It is how a
// mesh peer reaches this device's loopback-only server: the peer dials
// <meshIP>:port and lands on the local service, so nothing on the device has
// to bind a public or LAN interface.
//
// ServeLocal is idempotent: calling it again with the same port is a no-op.
// Calling it with a different port while serving returns an error; use
// StopServe first. Serving stops on StopServe or Close.
func (n *Node) ServeLocal(port int, localPort int) error {
	if port <= 0 || port > 65535 {
		return fmt.Errorf("mesh: invalid serve port %d", port)
	}
	if localPort <= 0 || localPort > 65535 {
		return fmt.Errorf("mesh: invalid local port %d", localPort)
	}
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.srv == nil && n.listen == nil {
		return errors.New("mesh: node not started")
	}
	if n.srvLn != nil {
		if n.srvPort == port {
			return nil
		}
		return fmt.Errorf("mesh: already serving port %d", n.srvPort)
	}
	listen := n.listen
	if listen == nil {
		srv := n.srv
		listen = func(network, addr string) (net.Listener, error) {
			return srv.Listen(network, addr)
		}
	}
	ln, err := listen("tcp", fmt.Sprintf(":%d", port))
	if err != nil {
		return err
	}
	n.srvLn = ln
	n.srvPort = port
	n.srvDead = false
	go n.serveLocal(ln, localPort)
	return nil
}

// serveLocal accepts until the listener is closed and bridges each connection
// to the fixed loopback target.
func (n *Node) serveLocal(ln net.Listener, localPort int) {
	target := net.JoinHostPort("127.0.0.1", strconv.Itoa(localPort))
	for {
		conn, err := ln.Accept()
		if err != nil {
			// StopServe/Close clear srvLn before closing it; if it is still
			// this listener, the tailnet listener died underneath us.
			n.mu.Lock()
			if n.srvLn == ln {
				n.srvDead = true
			}
			n.mu.Unlock()
			return
		}
		go func(c net.Conn) {
			upstream, err := net.DialTimeout("tcp", target, 15*time.Second)
			if err != nil {
				c.Close()
				return
			}
			proxyConns(c, upstream)
		}(conn)
	}
}

// StopServe stops the tailnet listener started by ServeLocal, if any.
func (n *Node) StopServe() error {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.stopServeLocked()
	return nil
}

func (n *Node) stopServeLocked() {
	if n.srvLn != nil {
		ln := n.srvLn
		n.srvLn = nil
		n.srvPort = 0
		ln.Close()
	}
	n.srvDead = false
}

// Health returns a one-line self-check for an app watchdog, as
// `state=<State()>;ip=<MeshIP()>;serve=<ok|dead|off>;warn=<codes>`:
//
//   - serve: "ok" while the ServeLocal listener accepts, "dead" when it
//     stopped accepting without StopServe/Close, "off" when not serving;
//   - warn: comma-separated tailscale health warnable codes currently
//     unhealthy (e.g. "not-in-map-poll" — no live map poll with the control
//     server, "mapresponse-timeout" — no netmap for a while, "no-derp-home",
//     "derp-timed-out"), sorted, empty when healthy.
//
// tsnet does not expose the last netmap time; the not-in-map-poll and
// mapresponse-timeout warnables are what tailscale itself raises when the
// netmap goes stale. Never blocks for long; safe to poll.
func (n *Node) Health() string {
	n.mu.Lock()
	srv := n.srv
	serve := "off"
	if n.srvLn != nil {
		serve = "ok"
	}
	if n.srvDead {
		serve = "dead"
	}
	n.mu.Unlock()
	return formatHealth(n.State(), n.MeshIP(), serve, warnCodes(srv))
}

func warnCodes(srv *tsnet.Server) []string {
	if srv == nil {
		return nil
	}
	sys := srv.Sys()
	if sys == nil {
		return nil
	}
	ht, ok := sys.HealthTracker.GetOK()
	if !ok || ht == nil {
		return nil
	}
	var codes []string
	for code := range ht.CurrentState().Warnings {
		codes = append(codes, string(code))
	}
	return codes
}

// formatHealth renders Health's line; ';' and ',' never appear in the fields
// it joins (state reasons are flattened).
func formatHealth(state, ip, serve string, warn []string) string {
	sort.Strings(warn)
	clean := strings.NewReplacer(";", " ", "\n", " ").Replace
	return "state=" + clean(state) + ";ip=" + ip + ";serve=" + serve + ";warn=" + strings.Join(warn, ",")
}

// StartProxy starts a loopback TCP proxy that forwards connections from
// 127.0.0.1:<localPort> through the tailnet to targetHost:targetPort, and
// returns the chosen local port.
//
// iOS networking cannot reach tailnet (100.64.0.0/10) addresses directly —
// the mesh is userspace and in-process — so URLSession must go through this
// proxy to reach mesh-registered services (e.g. an instance URL like
// http://100.64.0.2:4096 becomes http://127.0.0.1:<localPort>). TCP-level
// forwarding carries HTTP and WebSocket traffic unchanged.
//
// One proxy per node: calling again with the same target returns the
// running proxy's port; calling with a different target replaces the
// running proxy. The proxy stops on StopProxy or Close.
func (n *Node) StartProxy(targetHost string, targetPort int) (int, error) {
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.srv == nil {
		return 0, errors.New("mesh: node not started")
	}
	if targetHost == "" || targetPort <= 0 || targetPort > 65535 {
		return 0, fmt.Errorf("mesh: invalid proxy target %q port %d", targetHost, targetPort)
	}
	target := net.JoinHostPort(targetHost, strconv.Itoa(targetPort))
	if n.proxy != nil && n.proxy.target == target {
		return n.proxy.ln.Addr().(*net.TCPAddr).Port, nil
	}
	n.stopProxyLocked()

	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	p := &nodeProxy{target: target, ln: ln}
	n.proxy = p
	go n.serveProxy(p)
	return ln.Addr().(*net.TCPAddr).Port, nil
}

// serveProxy accepts loopback connections until the proxy's listener is
// closed (StopProxy/Close) and bridges each to the tailnet target.
func (n *Node) serveProxy(p *nodeProxy) {
	for {
		conn, err := p.ln.Accept()
		if err != nil {
			return // listener closed
		}
		go n.bridgeToTailnet(p, conn)
	}
}

// bridgeToTailnet dials the proxy's target through the tailnet and shuttles
// bytes between the loopback connection and the tailnet connection.
func (n *Node) bridgeToTailnet(p *nodeProxy, local net.Conn) {
	n.mu.Lock()
	srv := n.srv
	n.mu.Unlock()
	if srv == nil {
		local.Close()
		return
	}
	// 45s, not 15s: a freshly started node can need longer than 15s to reach
	// a peer the first time (mesh-node's reverse mode hit this 2026-09-30).
	ctx, cancel := context.WithTimeout(context.Background(), 45*time.Second)
	upstream, err := srv.Dial(ctx, "tcp", p.target)
	cancel()
	if err != nil {
		local.Close()
		return
	}
	proxyConns(local, upstream)
}

// StopProxy stops the loopback proxy started by StartProxy, if any.
func (n *Node) StopProxy() error {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.stopProxyLocked()
	return nil
}

func (n *Node) stopProxyLocked() {
	if n.proxy != nil {
		n.proxy.ln.Close()
		n.proxy = nil
	}
}

// StartProxyFor starts a loopback TCP proxy like StartProxy's, but one per
// target: any number run side by side, and none of them touches the proxy
// StartProxy owns. Calling again with the same target returns the running
// proxy's port. The proxy stops on StopProxyFor or Close.
func (n *Node) StartProxyFor(targetHost string, targetPort int) (int, error) {
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.srv == nil {
		return 0, errors.New("mesh: node not started")
	}
	if targetHost == "" || targetPort <= 0 || targetPort > 65535 {
		return 0, fmt.Errorf("mesh: invalid proxy target %q port %d", targetHost, targetPort)
	}
	target := net.JoinHostPort(targetHost, strconv.Itoa(targetPort))
	if p := n.extra[target]; p != nil {
		return p.ln.Addr().(*net.TCPAddr).Port, nil
	}
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	p := &nodeProxy{target: target, ln: ln}
	if n.extra == nil {
		n.extra = make(map[string]*nodeProxy)
	}
	n.extra[target] = p
	go n.serveProxy(p)
	return ln.Addr().(*net.TCPAddr).Port, nil
}

// StopProxyFor stops the proxy StartProxyFor started for this target, if any.
// It only stops accepting: connections already open through it stay up.
func (n *Node) StopProxyFor(targetHost string, targetPort int) error {
	n.mu.Lock()
	defer n.mu.Unlock()
	target := net.JoinHostPort(targetHost, strconv.Itoa(targetPort))
	if p := n.extra[target]; p != nil {
		p.ln.Close()
		delete(n.extra, target)
	}
	return nil
}

func (n *Node) stopExtraProxiesLocked() {
	for _, p := range n.extra {
		p.ln.Close()
	}
	n.extra = nil
}

// proxyConns shuttles bytes between a and b in both directions until both
// copies finish, then closes both. A half-close is propagated to the other
// side when the connection supports it (TCP), so a peer that signals EOF
// still receives the remaining response from the other direction. Mirrors
// proxyConn in cmd/mesh-node/proxy.go (kept as a copy: that one lives in
// package main and cannot be imported here).
func proxyConns(a, b net.Conn) {
	var wg sync.WaitGroup
	wg.Add(2)
	go func() {
		defer wg.Done()
		io.Copy(a, b)
		closeWrite(a)
	}()
	go func() {
		defer wg.Done()
		io.Copy(b, a)
		closeWrite(b)
	}()
	wg.Wait()
	a.Close()
	b.Close()
}

// closeWrite propagates EOF without closing the read side; a no-op for
// connection types without half-close support.
func closeWrite(c net.Conn) {
	if tc, ok := c.(*net.TCPConn); ok {
		_ = tc.CloseWrite()
	}
}

// Close shuts the node down and releases its resources. The Node must not be
// used afterwards; create a fresh one with NewNode to reconnect.
func (n *Node) Close() error {
	n.mu.Lock()
	defer n.mu.Unlock()
	n.stopProxyLocked()
	n.stopExtraProxiesLocked()
	n.stopServeLocked()
	if n.srv == nil {
		return nil
	}
	err := n.srv.Close()
	n.srv = nil
	return err
}
