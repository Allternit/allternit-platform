package mesh

import (
	"bufio"
	"io"
	"net"
	"strconv"
	"testing"
	"time"

	"tailscale.com/envknob"
	"tailscale.com/tsnet"
)

// serveTestNode returns a Node whose listen seam binds loopback, so ServeLocal
// can be exercised with no control server and no tailnet.
func serveTestNode(t *testing.T) *Node {
	t.Helper()
	n := NewNode("test")
	n.listen = func(network, addr string) (net.Listener, error) {
		return net.Listen("tcp", "127.0.0.1:0")
	}
	return n
}

// startEchoServer runs a TCP echo server until the test ends and returns its
// address as host:port.
func startEchoServer(t *testing.T) string {
	t.Helper()
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { ln.Close() })
	go func() {
		for {
			conn, err := ln.Accept()
			if err != nil {
				return
			}
			go func() {
				io.Copy(conn, conn)
				conn.Close()
			}()
		}
	}()
	return ln.Addr().String()
}

// TestServeLocalForwards: a connection accepted on the (seamed) tailnet
// listener lands on 127.0.0.1:localPort and bytes flow both ways, exactly as
// a mesh peer dialing <meshIP>:8200 would reach the phone's local server.
func TestServeLocalForwards(t *testing.T) {
	target := startEchoServer(t)

	n := serveTestNode(t)
	if err := n.ServeLocal(8200, mustPort(t, target)); err != nil {
		t.Fatal(err)
	}

	ln := currentServeListener(t, n)
	client, err := net.Dial("tcp", ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	client.SetDeadline(time.Now().Add(5 * time.Second))

	if _, err := client.Write([]byte("ping\n")); err != nil {
		t.Fatal(err)
	}
	line, err := bufio.NewReader(client).ReadString('\n')
	if err != nil {
		t.Fatalf("reading echo through ServeLocal: %v", err)
	}
	if line != "ping\n" {
		t.Fatalf("echo mismatch: got %q", line)
	}
}

// TestServeLocalIdempotent: a second ServeLocal with the same port is a no-op;
// a different port is an error until StopServe.
func TestServeLocalIdempotent(t *testing.T) {
	target := startEchoServer(t)
	n := serveTestNode(t)
	if err := n.ServeLocal(8200, mustPort(t, target)); err != nil {
		t.Fatal(err)
	}
	if err := n.ServeLocal(8200, mustPort(t, target)); err != nil {
		t.Fatalf("same-port ServeLocal should be a no-op, got %v", err)
	}
	if err := n.ServeLocal(8201, mustPort(t, target)); err == nil {
		t.Fatal("different-port ServeLocal should fail while serving")
	}
	if err := n.StopServe(); err != nil {
		t.Fatal(err)
	}
	if err := n.ServeLocal(8201, mustPort(t, target)); err != nil {
		t.Fatalf("ServeLocal after StopServe should work, got %v", err)
	}
	n.StopServe()
}

// TestServeLocalRequiresStart: without a started node (and no test seam) the
// call fails fast instead of panicking or binding.
func TestServeLocalRequiresStart(t *testing.T) {
	n := NewNode("test")
	if err := n.ServeLocal(8200, 8080); err == nil {
		t.Fatal("ServeLocal on an unstarted node should fail")
	}
}

// TestServeLocalRejectsBadPorts: both ports are validated up front.
func TestServeLocalRejectsBadPorts(t *testing.T) {
	n := serveTestNode(t)
	for _, ports := range [][2]int{{0, 8080}, {8200, 0}, {70000, 8080}, {8200, -1}} {
		if err := n.ServeLocal(ports[0], ports[1]); err == nil {
			t.Fatalf("ServeLocal(%d, %d) should be rejected", ports[0], ports[1])
		}
	}
}

// TestServeLocalDialFailureClosesConn: when the loopback target is not
// listening, the accepted connection is closed (EOF) rather than hung.
func TestServeLocalDialFailureClosesConn(t *testing.T) {
	n := serveTestNode(t)
	if err := n.ServeLocal(8200, 1); err != nil { // port 1: nothing listens
		t.Fatal(err)
	}
	ln := currentServeListener(t, n)
	client, err := net.Dial("tcp", ln.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()
	client.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := client.Read(make([]byte, 1)); err != io.EOF {
		t.Fatalf("expected EOF when target dial fails, got %v", err)
	}
	n.StopServe()
}

// TestCloseStopsServe: Close tears down a serving listener too.
func TestCloseStopsServe(t *testing.T) {
	n := serveTestNode(t)
	if err := n.ServeLocal(8200, 8080); err != nil {
		t.Fatal(err)
	}
	if err := n.Close(); err != nil {
		t.Fatal(err)
	}
	n.mu.Lock()
	serving := n.srvLn != nil
	n.mu.Unlock()
	if serving {
		t.Fatal("listener still live after Close")
	}
}

// TestStartProxyForLeavesOtherProxiesAlone: a second target gets its own port
// and the first, and StartProxy's, still accept. The node has no tailnet, so an
// accepted connection is closed (EOF); a stopped proxy refuses it instead.
func TestStartProxyForLeavesOtherProxiesAlone(t *testing.T) {
	n := NewNode("test")
	n.srv = &tsnet.Server{} // never started; only checked for nil here
	start := func(f func(string, int) (int, error), host string) int {
		t.Helper()
		port, err := f(host, 8478)
		if err != nil {
			t.Fatal(err)
		}
		return port
	}
	paired := start(n.StartProxy, "100.64.0.1")
	first := start(n.StartProxyFor, "100.64.0.2")
	second := start(n.StartProxyFor, "100.64.0.3")
	if again := start(n.StartProxyFor, "100.64.0.2"); again != first {
		t.Fatalf("same target moved from port %d to %d", first, again)
	}
	// Without a server the bridge closes the connection instead of dialing.
	n.mu.Lock()
	n.srv = nil
	n.mu.Unlock()

	answers := func(port int) bool {
		t.Helper()
		conn, err := net.Dial("tcp", net.JoinHostPort("127.0.0.1", strconv.Itoa(port)))
		if err != nil {
			return false
		}
		defer conn.Close()
		conn.SetDeadline(time.Now().Add(5 * time.Second))
		_, err = conn.Read(make([]byte, 1))
		return err == io.EOF
	}
	for _, port := range []int{paired, first, second} {
		if !answers(port) {
			t.Fatalf("port %d stopped answering", port)
		}
	}
	if err := n.StopProxyFor("100.64.0.3", 8478); err != nil {
		t.Fatal(err)
	}
	if answers(second) || !answers(first) || !answers(paired) {
		t.Fatal("StopProxyFor must stop its own target only")
	}
	if err := n.Close(); err != nil {
		t.Fatal(err)
	}
	if answers(first) || answers(paired) {
		t.Fatal("Close must stop every proxy")
	}
}

func mustPort(t *testing.T, hostPort string) int {
	t.Helper()
	_, portStr, err := net.SplitHostPort(hostPort)
	if err != nil {
		t.Fatal(err)
	}
	port, err := strconv.Atoi(portStr)
	if err != nil {
		t.Fatal(err)
	}
	return port
}

func currentServeListener(t *testing.T, n *Node) net.Listener {
	t.Helper()
	n.mu.Lock()
	defer n.mu.Unlock()
	if n.srvLn == nil {
		t.Fatal("node is not serving")
	}
	return n.srvLn
}

func TestNoLogUploadsToTailscale(t *testing.T) {
	if !envknob.NoLogsNoSupport() {
		t.Fatal("package init must switch tsnet's log uploads off")
	}
}

// TestHealthServeStates: Health reports serve=off before ServeLocal, ok while
// the listener accepts, dead when the listener dies on its own, and off again
// after a clean StopServe (which must not count as dead).
func TestHealthServeStates(t *testing.T) {
	n := serveTestNode(t)
	if h := n.Health(); h != "state=stopped;ip=;serve=off;warn=" {
		t.Fatalf("before serve: %q", h)
	}
	if err := n.ServeLocal(8200, 8080); err != nil {
		t.Fatal(err)
	}
	if h := n.Health(); h != "state=stopped;ip=;serve=ok;warn=" {
		t.Fatalf("serving: %q", h)
	}
	// The tailnet listener dies underneath the node.
	currentServeListener(t, n).Close()
	deadline := time.Now().Add(2 * time.Second)
	for n.Health() != "state=stopped;ip=;serve=dead;warn=" {
		if time.Now().After(deadline) {
			t.Fatalf("listener death not reported: %q", n.Health())
		}
		time.Sleep(10 * time.Millisecond)
	}
	// StopServe clears it; a clean stop is never reported as dead.
	n.StopServe()
	if err := n.ServeLocal(8200, 8080); err != nil {
		t.Fatal(err)
	}
	n.StopServe()
	time.Sleep(50 * time.Millisecond)
	if h := n.Health(); h != "state=stopped;ip=;serve=off;warn=" {
		t.Fatalf("after clean stop: %q", h)
	}
}

func TestFormatHealthSortsAndFlattens(t *testing.T) {
	got := formatHealth("error:a;b\nc", "100.64.0.16", "ok", []string{"no-derp-home", "not-in-map-poll"})
	want := "state=error:a b c;ip=100.64.0.16;serve=ok;warn=no-derp-home,not-in-map-poll"
	if got != want {
		t.Fatalf("got %q want %q", got, want)
	}
}
