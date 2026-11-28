// Package daemon_test exercises the running server: the protocol, the runner,
// its events and the hidden-value rule, all through a real socket.
package daemon_test

import (
	"os"
	"os/exec"
	"context"
	"encoding/json"
	"runtime"
	"slices"
	"strings"
	"testing"
	"time"

	"workspace-manager/shared/api"
	"workspace-manager/shared/client"
	"workspace-manager/shared/rpc"
	"workspace-manager/shared/api/types"
	"workspace-manager/daemon"
	"workspace-manager/daemon/db"
)

// startServer runs a daemon in the test process on a fresh data folder and
// returns a client connected to it.
func startServer(t *testing.T) *client.Client {
	t.Helper()
	dir := t.TempDir()
	t.Setenv("WM_DATA_DIR", dir)
	t.Setenv("WM_DAEMON_IDLE", "2m")

	if exe := os.Getenv("WM_TEST_DAEMON"); exe != "" {
		return startExternalServer(t, exe)
	}

	database, err := db.Open()
	if err != nil {
		t.Fatalf("open database: %v", err)
	}
	t.Cleanup(func() { _ = database.Close() })

	d, err := daemon.New(database, nil)
	if err != nil {
		t.Fatalf("new daemon: %v", err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan error, 1)
	go func() { done <- d.Run(ctx) }()
	t.Cleanup(func() {
		d.Stop()
		cancel()
		select {
		case <-done:
		case <-time.After(5 * time.Second):
			t.Errorf("the daemon did not stop")
		}
	})

	// Wait for the socket, then connect.
	var c *client.Client
	for i := 0; i < 50; i++ {
		c, err = client.Dial(client.Options{Kind: "agent", Version: "test"})
		if err == nil {
			t.Cleanup(func() { _ = c.Close() })
			return c
		}
		time.Sleep(50 * time.Millisecond)
	}
	t.Fatalf("dial: %v", err)
	return nil
}

// makeApp creates a workspace and an app in the temp data folder.
func makeApp(t *testing.T, c *client.Client) types.App {
	t.Helper()
	var ws types.Workspace
	if err := c.Call(api.MethodWorkspacesCreate, types.WorkspaceCreateInput{Name: "test"}, &ws); err != nil {
		t.Fatalf("create workspace: %v", err)
	}
	proj := t.TempDir()
	var app types.App
	if err := c.Call(api.MethodAppsCreate, map[string]any{
		"workspaceID": ws.ID,
		"body":        types.AppCreateInput{Name: "app", ProjectPath: proj},
	}, &app); err != nil {
		t.Fatalf("create app: %v", err)
	}
	return app
}

// waitEvent reads raw events until match returns a value.
func waitEvent[V any](t *testing.T, events <-chan json.RawMessage, match func(json.RawMessage) (V, bool)) V {
	t.Helper()
	deadline := time.After(30 * time.Second)
	for {
		select {
		case raw := <-events:
			if v, ok := match(raw); ok {
				return v
			}
		case <-deadline:
			t.Fatal("timed out waiting for an event")
		}
	}
}

func TestRunnerSessionOverTheProtocol(t *testing.T) {
	// The command prints a ready URL and then stays up until it is stopped,
	// so the session is alive for the conflict check below.
	runCommand := "echo Local: http://localhost:9998"
	switch runtime.GOOS {
	case "windows":
		runCommand += " && timeout /t 60 /nobreak > nul"
	default:
		runCommand += " && sleep 60"
	}

	c := startServer(t)
	app := makeApp(t, c)

	// A command that prints a ready URL and exits.
	if err := c.Call(api.MethodRunConfigSave, map[string]any{
		"appID": app.ID,
		"kind":  types.KindRun,
		"body": types.RunConfigSaveInput{
			Commands: []types.RunCommandInput{{Command: runCommand}},
		},
	}, nil); err != nil {
		t.Fatalf("save run config: %v", err)
	}

	events, err := c.SubscribeRaw(api.SubscribeInput{
		Types: []api.EventType{api.EventRunner},
		Apps:  []int64{app.ID},
	})
	if err != nil {
		t.Fatalf("subscribe: %v", err)
	}

	var started types.StatusEvent
	if err := c.Call(api.MethodRunnerRun, map[string]any{"appID": app.ID}, &started); err != nil {
		t.Fatalf("run: %v", err)
	}
	if !started.Running {
		t.Fatalf("the session did not start: %+v", started)
	}

	// The runner detects the URL in the output and reports it on the next
	// status event.
	status := waitEvent(t, events, func(raw json.RawMessage) (types.StatusEvent, bool) {
		var re struct {
			AppID int64           `json:"appId"`
			Data  json.RawMessage `json:"data"`
		}
		if err := json.Unmarshal(raw, &re); err != nil {
			return types.StatusEvent{}, false
		}
		var ev types.StatusEvent
		if err := json.Unmarshal(re.Data, &ev); err != nil || ev.Type != "status" {
			return types.StatusEvent{}, false
		}
		for _, p := range ev.Processes {
			for _, u := range p.URLs {
				if strings.Contains(u, "9998") {
					return ev, true
				}
			}
		}
		return types.StatusEvent{}, false
	})
	if len(status.Processes) == 0 {
		t.Fatalf("no processes in the status event")
	}

	// A second run while the session is alive is a conflict.
	err = c.Call(api.MethodRunnerRun, map[string]any{"appID": app.ID, "configSetID": started.ConfigSetID}, nil)
	if kind := api.KindOf(err); kind != api.KindConflict {
		t.Fatalf("second run: want a conflict, got %v (%v)", kind, err)
	}

	// The output buffer holds what the command printed.
	var out types.RunnerOutput
	if err := c.Call(api.MethodRunnerOutput, map[string]any{
		"appID": app.ID, "commandID": started.Processes[0].CommandID,
	}, &out); err != nil {
		t.Fatalf("output: %v", err)
	}
	if out.Data == "" {
		t.Errorf("the output buffer is empty")
	}

	if err := c.Call(api.MethodRunnerStop, map[string]any{"appID": app.ID}, nil); err != nil {
		t.Fatalf("stop: %v", err)
	}
}

func TestAgentClientCannotSeeHiddenValues(t *testing.T) {
	c := startServer(t)
	app := makeApp(t, c)

	hidden := true
	if err := c.Call(api.MethodEnvVarsCreate, map[string]any{
		"appID": app.ID,
		"body":  types.EnvVarCreateInput{Key: "SECRET", Private: &hidden},
	}, nil); err != nil {
		t.Fatalf("create hidden var: %v", err)
	}

	// The value is blanked for an agent client.
	var vars []types.EnvVar
	if err := c.Call(api.MethodEnvVarsList, map[string]any{"appID": app.ID}, &vars); err != nil {
		t.Fatalf("list vars: %v", err)
	}
	for _, v := range vars {
		if v.Key == "SECRET" {
			if v.Value != "" {
				t.Errorf("a hidden value leaked to an agent client: %q", v.Value)
			}
			return
		}
	}
	t.Fatalf("the hidden var is missing from the list")
}

// TestUnnamedClientIsTreatedAsAgent covers the least-privilege defaults: a
// client that omits its kind is an agent, so AI-excluded values stay hidden.
func TestUnnamedClientIsTreatedAsAgent(t *testing.T) {
	c := startServer(t)
	app := makeApp(t, c)

	hidden := true
	value := "s3cret"
	if err := c.Call(api.MethodEnvVarsCreate, map[string]any{
		"appID": app.ID,
		"body":  types.EnvVarCreateInput{Key: "SECRET", Value: &value, Private: &hidden},
	}, nil); err != nil {
		t.Fatalf("create hidden var: %v", err)
	}

	unnamed, err := client.Dial(client.Options{Version: "test"})
	if err != nil {
		t.Fatalf("dial unnamed: %v", err)
	}
	t.Cleanup(func() { _ = unnamed.Close() })
	if kind := unnamed.Kind(); kind != "agent" {
		t.Errorf("an unnamed client is %q, want %q", kind, "agent")
	}

	var vars []types.EnvVar
	if err := unnamed.Call(api.MethodEnvVarsList, map[string]any{"appID": app.ID}, &vars); err != nil {
		t.Fatalf("list vars: %v", err)
	}
	for _, v := range vars {
		if v.Key == "SECRET" {
			if v.Value != "" {
				t.Errorf("a hidden value leaked to an unnamed client: %q", v.Value)
			}
			return
		}
	}
	t.Fatalf("the hidden var is missing from the list")
}

// TestCallsBeforeHelloAreRefused covers the handshake rule: the server does not
// know a client's kind until hello, so it refuses everything before it. A
// client cannot skip the handshake and be mistaken for the GUI.
func TestCallsBeforeHelloAreRefused(t *testing.T) {
	startServer(t)

	raw, err := rpc.Dial(api.SocketPath())
	if err != nil {
		t.Fatalf("dial raw: %v", err)
	}
	t.Cleanup(func() { _ = raw.Close() })

	var ws []types.Workspace
	err = raw.Call(api.MethodWorkspacesList, nil, &ws)
	if err == nil {
		t.Fatalf("an un-hellod client called workspaces.list: %v", ws)
	}
	if kind := api.KindOf(err); kind != api.KindUnavailable {
		t.Errorf("kind = %q, want %q", kind, api.KindUnavailable)
	}

	// The same connection works once it has handshaked, so the rule is only
	// about order.
	if err := raw.Call(api.MethodHello, api.ClientInfo{Kind: "agent", Version: "test"}, nil); err != nil {
		t.Fatalf("hello: %v", err)
	}
	if err := raw.Call(api.MethodWorkspacesList, nil, &ws); err != nil {
		t.Fatalf("workspaces.list after hello: %v", err)
	}
}

func TestUnknownMethodFails(t *testing.T) {
	c := startServer(t)
	err := c.Call("nope.notAMethod", nil, nil)
	if err == nil {
		t.Fatal("an unknown method succeeded")
	}
}

// dataChanged matches one entity's changed event, so a test can wait for it.
func dataChanged(entity string) func(json.RawMessage) (api.DataChanged, bool) {
	return func(raw json.RawMessage) (api.DataChanged, bool) {
		var re struct {
			Type api.EventType   `json:"type"`
			Data api.DataChanged `json:"data"`
		}
		if err := json.Unmarshal(raw, &re); err != nil || re.Type != api.EventDataChanged || re.Data.Entity != entity {
			return api.DataChanged{}, false
		}
		return re.Data, true
	}
}

// TestWritesAreAnnouncedAsDataChanged covers the event clients reload from: a
// write names the app it belongs to, so the GUI knows whose data changed.
func TestWritesAreAnnouncedAsDataChanged(t *testing.T) {
	c := startServer(t)
	app := makeApp(t, c)

	events, err := c.SubscribeRaw(api.SubscribeInput{Types: []api.EventType{api.EventDataChanged}})
	if err != nil {
		t.Fatalf("subscribe: %v", err)
	}

	// Deleting an app reports its id.
	if err := c.Call(api.MethodAppsDelete, map[string]any{"id": app.ID}, nil); err != nil {
		t.Fatalf("delete app: %v", err)
	}
	deleted := waitEvent(t, events, dataChanged("app"))
	found := false
	for _, id := range deleted.IDs {
		if id == app.ID {
			found = true
		}
	}
	if !found {
		t.Errorf("the deleted app id is missing from %v", deleted.IDs)
	}

	// A write to an app's own data (an env var lives in its config set) reports
	// the app id, not the row's or the config set's id. A second config set
	// makes those ids differ, so a regression cannot pass by coincidence.
	other := makeApp(t, c)
	var set types.ConfigSet
	if err := c.Call(api.MethodConfigSetsCreate, map[string]any{
		"appID": other.ID,
		"body":  types.ConfigSetCreateInput{Name: "extra"},
	}, &set); err != nil {
		t.Fatalf("create config set: %v", err)
	}
	if set.ID == other.ID {
		t.Fatalf("the test needs a config set id that differs from the app id (both %d)", set.ID)
	}
	value := "3000"
	visible := false
	var created types.EnvVar
	if err := c.Call(api.MethodEnvVarsCreate, map[string]any{
		"appID": other.ID,
		"body":  types.EnvVarCreateInput{Key: "PORT", Value: &value, Private: &visible},
	}, &created); err != nil {
		t.Fatalf("create env var: %v", err)
	}
	// Consume the create event: the update and delete below must each announce
	// the app themselves.
	if got := waitEvent(t, events, dataChanged("envVar")); !slices.Contains(got.IDs, other.ID) {
		t.Errorf("creating an env var reported ids %v, want the app id %d", got.IDs, other.ID)
	}

	next := "4000"
	if err := c.Call(api.MethodEnvVarsUpdate, map[string]any{
		"id":   created.ID,
		"body": types.EnvVarUpdateInput{Value: &next},
	}, nil); err != nil {
		t.Fatalf("update env var: %v", err)
	}
	updated := waitEvent(t, events, dataChanged("envVar"))
	if !slices.Contains(updated.IDs, other.ID) || slices.Contains(updated.IDs, set.ID) {
		t.Errorf("updating an env var reported ids %v, want the app id %d", updated.IDs, other.ID)
	}

	if err := c.Call(api.MethodEnvVarsDelete, map[string]any{"id": created.ID}, nil); err != nil {
		t.Fatalf("delete env var: %v", err)
	}
	removed := waitEvent(t, events, dataChanged("envVar"))
	if !slices.Contains(removed.IDs, other.ID) || slices.Contains(removed.IDs, set.ID) {
		t.Errorf("deleting an env var reported ids %v, want the app id %d", removed.IDs, other.ID)
	}
}

func TestDataFolderIsolation(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("WM_DATA_DIR", dir)
	if got := api.DataDir(); got != dir {
		t.Fatalf("WM_DATA_DIR is ignored: got %q want %q", got, dir)
	}
	if got := db.DataDir(); got != dir {
		t.Fatalf("the database ignores WM_DATA_DIR: got %q want %q", got, dir)
	}
}


// TestApplyChangesWritesAndSkipsHidden covers the GUI's one-call write of a
// reviewed patch: it upserts visible values and never touches AI-excluded ones.
func TestApplyChangesWritesAndSkipsHidden(t *testing.T) {
	c := startServer(t)
	app := makeApp(t, c)

	visible, hidden := false, true
	one, secret := "1", "secret"
	for _, v := range []types.EnvVarCreateInput{
		{Key: "PORT", Value: &one, Private: &visible},
		{Key: "SECRET", Value: &secret, Private: &hidden},
	} {
		if err := c.Call(api.MethodEnvVarsCreate, map[string]any{"appID": app.ID, "body": v}, nil); err != nil {
			t.Fatalf("create %s: %v", v.Key, err)
		}
	}
	var sets []types.ConfigSet
	if err := c.Call(api.MethodConfigSetsList, map[string]any{"appID": app.ID}, &sets); err != nil || len(sets) == 0 {
		t.Fatalf("config sets: %v (%d)", err, len(sets))
	}

	patch := types.AppAIPatch{Env: &types.AppAIEnvPatch{Upsert: []types.AppAIEnvUpsert{
		{Key: "PORT", Value: "2"}, {Key: "SECRET", Value: "leaked"}, {Key: "NEW", Value: "x"},
	}}}
	params := map[string]any{"appID": app.ID, "configSetID": sets[0].ID, "patch": patch}
	// Agent clients cannot apply changes; only the GUI can.
	if err := c.Call(api.MethodConfigSetsApplyChanges, params, nil); err == nil {
		t.Fatalf("an agent client applied changes")
	}
	gui, err := client.Dial(client.Options{Kind: "gui", Version: "test"})
	if err != nil {
		t.Fatalf("dial gui: %v", err)
	}
	t.Cleanup(func() { _ = gui.Close() })
	if err := gui.Call(api.MethodConfigSetsApplyChanges, params, nil); err != nil {
		t.Fatalf("apply: %v", err)
	}

	var vars []types.EnvVar
	if err := gui.Call(api.MethodEnvVarsList, map[string]any{"appID": app.ID}, &vars); err != nil {
		t.Fatalf("list vars: %v", err)
	}
	got := map[string]string{}
	for _, v := range vars {
		got[v.Key] = v.Value
	}
	if got["PORT"] != "2" || got["NEW"] != "x" || got["SECRET"] != "secret" {
		t.Fatalf("env after apply: %v", got)
	}
}

// TestGUIOnlyMethods covers the split: settings, shared worktree paths and
// starting a run in a worktree are for the GUI, and the git methods are not
// served at all (git runs in the GUI process).
func TestGUIOnlyMethods(t *testing.T) {
	agent := startServer(t)
	app := makeApp(t, agent)

	gui, err := client.Dial(client.Options{Kind: "gui", Version: "test"})
	if err != nil {
		t.Fatalf("dial gui: %v", err)
	}
	t.Cleanup(func() { _ = gui.Close() })

	for _, method := range []string{api.MethodSettingsGet, api.MethodWorktreeLinksGet, api.MethodRunnerStartIn} {
		err := agent.Call(method, map[string]any{"appID": app.ID}, nil)
		if err == nil || api.KindOf(err) != api.KindUnavailable {
			t.Errorf("agent call to %s: got %v, want an unavailable error", method, err)
		}
	}

	if err := gui.Call(api.MethodSettingsGet, nil, nil); err != nil {
		t.Errorf("gui settings.get: %v", err)
	}

	var saved []string
	if err := gui.Call(api.MethodWorktreeLinksSave, map[string]any{"appID": app.ID, "paths": []string{"node_modules"}}, &saved); err != nil {
		t.Fatalf("worktreeLinks.save: %v", err)
	}
	var got []string
	if err := gui.Call(api.MethodWorktreeLinksGet, map[string]any{"appID": app.ID}, &got); err != nil || !slices.Equal(got, saved) {
		t.Errorf("worktreeLinks.get = %v, %v; want %v", got, err, saved)
	}

	// A folder that does not exist is refused before anything starts.
	err = gui.Call(api.MethodRunnerStartIn, map[string]any{
		"appID": app.ID, "kind": types.KindDev, "dir": t.TempDir() + "/missing",
	}, nil)
	if err == nil {
		t.Errorf("runner.startIn accepted a missing folder")
	}

	// Git is not a daemon method any more.
	if err := gui.Call("git.info", map[string]any{"appID": app.ID}, nil); err == nil {
		t.Errorf("git.info is still served by the daemon")
	}
}

// TestTCPEndpointNeedsTheToken covers the loopback endpoint:
// hello without the right token is refused and nothing else
// runs; with it the client is served like any other.
func TestTCPEndpointNeedsTheToken(t *testing.T) {
	startServer(t)

	raw, err := os.ReadFile(api.EndpointPath())
	if err != nil {
		t.Fatalf("endpoint file: %v", err)
	}
	var ep api.Endpoint
	if err := json.Unmarshal(raw, &ep); err != nil || ep.Addr == "" || ep.Token == "" {
		t.Fatalf("endpoint = %s, %v", raw, err)
	}

	dial := func(token string) (*rpc.Conn, error) {
		c, err := rpc.DialTCP(ep.Addr)
		if err != nil {
			return nil, err
		}
		err = c.Call(api.MethodHello, api.ClientInfo{Kind: "gui", Version: "test", Token: token}, nil)
		if err != nil {
			_ = c.Close()
			return nil, err
		}
		return c, nil
	}

	if _, err := dial("wrong"); err == nil {
		t.Fatal("hello with a wrong token was accepted")
	}
	c, err := dial(ep.Token)
	if err != nil {
		t.Fatalf("hello with the token: %v", err)
	}
	defer c.Close()
	var ws []types.Workspace
	if err := c.Call(api.MethodWorkspacesList, nil, &ws); err != nil {
		t.Fatalf("workspaces.list over TCP: %v", err)
	}
}

// startExternalServer runs the daemon from another executable (for example the
// Rust build) on the test's data folder, so this suite can be run against it:
// WM_TEST_DAEMON=<path> go test ./daemon -run ...
func startExternalServer(t *testing.T, exe string) *client.Client {
	t.Helper()
	cmd := exec.Command(exe, "daemon")
	cmd.Env = os.Environ()
	if err := cmd.Start(); err != nil {
		t.Fatalf("start %s: %v", exe, err)
	}
	exited := make(chan struct{})
	go func() { _ = cmd.Wait(); close(exited) }()
	var c *client.Client
	var err error
	for i := 0; i < 100; i++ {
		c, err = client.Dial(client.Options{Kind: "agent", Version: "test"})
		if err == nil {
			t.Cleanup(func() {
				_ = c.Call(api.MethodStop, nil, nil)
				_ = c.Close()
				select {
				case <-exited:
				case <-time.After(5 * time.Second):
					_ = cmd.Process.Kill()
				}
			})
			return c
		}
		time.Sleep(50 * time.Millisecond)
	}
	_ = cmd.Process.Kill()
	t.Fatalf("dial: %v", err)
	return nil
}
