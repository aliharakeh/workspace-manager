package mcp

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"workspace-manager/shared/api"
	"workspace-manager/shared/api/types"
	"workspace-manager/shared/client"
)

// TestStartsDaemonAndServesTools exercises the combined executable, including
// Windows GUI-subsystem stdio and auto-starting the same binary as the daemon.
func TestStartsDaemonAndServesTools(t *testing.T) {
	bin := t.TempDir()
	suffix := ""
	if runtime.GOOS == "windows" {
		suffix = ".exe"
	}
	exe := filepath.Join(bin, "workspace-manager"+suffix)
	build := []string{"build", "-tags", "production", "-o", exe}
	if runtime.GOOS == "windows" {
		build = append(build, "-ldflags=-H windowsgui")
	}
	build = append(build, "..")
	if out, err := exec.Command("go", build...).CombinedOutput(); err != nil {
		t.Fatalf("build workspace-manager: %v\n%s", err, out)
	}

	data := t.TempDir()

	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	t.Cleanup(cancel)
	cmd := exec.CommandContext(ctx, exe, "mcp")
	cmd.Env = append(os.Environ(), "WM_DATA_DIR="+data, "WM_DAEMON="+os.Getenv("WM_TEST_DAEMON"))
	stdin, _ := cmd.StdinPipe()
	stdout, _ := cmd.StdoutPipe()
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		// Stop the daemon the server started, then the server.
		_ = send(stdin, bufio.NewReader(stdout), 99, "tools/call", map[string]any{
			"name": "wm_call", "arguments": map[string]any{"method": "server.stop"},
		})
		_ = stdin.Close()
		_ = cmd.Wait()
		// server.stop replies before exiting; wait for the detached Windows image
		// to be released before TempDir tries to remove it.
		deadline := time.Now().Add(5 * time.Second)
		for {
			err := os.Remove(exe)
			if err == nil || os.IsNotExist(err) {
				break
			}
			if time.Now().After(deadline) {
				t.Errorf("daemon did not release executable: %v", err)
				break
			}
			time.Sleep(20 * time.Millisecond)
		}
	})
	out := bufio.NewReader(stdout)

	init := send(stdin, out, 1, "initialize", map[string]any{"protocolVersion": "2025-06-18"})
	if init["result"] == nil {
		t.Fatalf("initialize: %v", init)
	}

	list := send(stdin, out, 2, "tools/list", nil)
	if !strings.Contains(toJSON(list), `"wm_overview"`) {
		t.Fatalf("tools/list has no wm_overview: %v", list)
	}
	if strings.Contains(toJSON(list), `"git`) {
		t.Errorf("tools/list exposes git: %v", list)
	}

	// Race GUI and MCP auto-starts against a fresh folder. They must converge on
	// the same daemon, preserve both writes and deliver changes to the GUI.
	t.Setenv("WM_DATA_DIR", data)
	daemonExe := exe
	if ext := os.Getenv("WM_TEST_DAEMON"); ext != "" {
		daemonExe = ext // run the suite against another daemon build
	}
	t.Setenv("WM_DAEMON", daemonExe)
	type connected struct {
		c   *client.Client
		err error
	}
	guiReady := make(chan connected, 1)
	go func() {
		c, err := client.Dial(client.Options{Kind: "gui", Start: client.StartDaemon()})
		guiReady <- connected{c, err}
	}()

	create := mcpCall(t, stdin, out, 3, "wm_call", map[string]any{
		"method": "workspaces.create", "params": map[string]any{"name": "mcp-ws"},
	})
	if !strings.Contains(create, "mcp-ws") {
		t.Fatalf("workspaces.create: %s", create)
	}
	gui := <-guiReady
	if gui.err != nil {
		t.Fatalf("GUI concurrent startup: %v", gui.err)
	}
	defer gui.c.Close()
	var workspaces []types.Workspace
	if err := gui.c.Call(api.MethodWorkspacesList, nil, &workspaces); err != nil || len(workspaces) != 1 || workspaces[0].Name != "mcp-ws" {
		t.Fatalf("GUI cannot see MCP write: %+v, %v", workspaces, err)
	}
	events, err := gui.c.SubscribeRaw(api.SubscribeInput{})
	if err != nil {
		t.Fatal(err)
	}
	var ws types.Workspace
	if err := gui.c.Call(api.MethodWorkspacesCreate, types.WorkspaceCreateInput{Name: "gui-ws"}, &ws); err != nil {
		t.Fatal(err)
	}
	overview := mcpCall(t, stdin, out, 4, "wm_overview", map[string]any{})
	if !strings.Contains(overview, "mcp-ws") {
		t.Fatalf("wm_overview misses the workspace: %s", overview)
	}

	if !strings.Contains(overview, "gui-ws") {
		t.Fatalf("MCP cannot see GUI write: %s", overview)
	}
	mcpCall(t, stdin, out, 6, "wm_call", map[string]any{
		"method": "workspaces.create", "params": map[string]any{"name": "event-ws"},
	})
	deadline := time.After(5 * time.Second)
	found := false
	for !found {
		select {
		case raw := <-events:
			var ev struct {
				Type api.EventType   `json:"type"`
				Data json.RawMessage `json:"data"`
			}
			if json.Unmarshal(raw, &ev) != nil || ev.Type != api.EventDataChanged {
				continue
			}
			var change api.DataChanged
			if json.Unmarshal(ev.Data, &change) == nil && change.Entity == "workspace" {
				for _, id := range change.IDs {
					if id != ws.ID {
						found = true
					}
				}
			}
		case <-deadline:
			t.Fatal("GUI missed MCP workspace change event")
		}
	}

	// Choose a config set on the run itself, leaving the app's active set alone.
	call := func(name string, args map[string]any, target any) {
		t.Helper()
		resp := send(stdin, out, 10, "tools/call", map[string]any{"name": name, "arguments": args})
		result, ok := resp["result"].(map[string]any)
		if !ok || result["isError"] == true {
			t.Fatalf("%s: %v", name, resp)
		}
		if (name == "wm_diagnostics" || name == "wm_wait") && result["structuredContent"] == nil {
			t.Fatalf("%s omitted structuredContent", name)
		}
		if target != nil {
			content := result["content"].([]any)[0].(map[string]any)["text"].(string)
			if err := json.Unmarshal([]byte(content), target); err != nil {
				t.Fatalf("decode %s: %v", name, err)
			}
		}
	}
	var app types.App
	call("wm_app", map[string]any{"action": "create", "name": "demo", "workspace": "mcp-ws", "path": t.TempDir()}, &app)
	var note types.Note
	call("wm_notes", map[string]any{"action": "save", "title": "Release", "content": "Context", "items": []any{map[string]any{"text": "Ship", "done": true}, map[string]any{"text": "Verify", "done": false}}}, &note)
	var notes []types.Note
	call("wm_notes", map[string]any{"action": "list"}, &notes)
	if len(notes) != 1 || notes[0].Title != "Release" || len(notes[0].Items) != 2 || !notes[0].Items[0].Done || notes[0].Items[1].Done {
		t.Fatalf("MCP lost note title or checklist completion: %+v", notes)
	}
	call("wm_notes", map[string]any{"action": "delete", "id": note.ID}, nil)
	call("wm_notes", map[string]any{"action": "list"}, &notes)
	if len(notes) != 0 {
		t.Fatalf("MCP did not delete note: %+v", notes)
	}
	var secret types.EnvVar
	call("wm_env", map[string]any{"action": "set", "key": "SECRET", "value": "original-secret", "private": true}, &secret)
	if secret.Value != "" || !secret.Private {
		t.Fatal("creating a hidden variable exposed its value")
	}
	// Omitting hidden must preserve the flag rather than making the variable visible.
	call("wm_env", map[string]any{"action": "set", "key": "SECRET", "value": "replacement-secret"}, &secret)
	if secret.Value != "" || !secret.Private {
		t.Fatal("updating a hidden variable exposed its value")
	}
	var vars []types.EnvVar
	call("wm_env", map[string]any{"action": "list"}, &vars)
	if len(vars) != 1 || vars[0].Value != "" || !vars[0].Private {
		t.Fatal("listing a hidden variable exposed its value")
	}
	refused := send(stdin, out, 11, "tools/call", map[string]any{
		"name": "wm_env", "arguments": map[string]any{"action": "set", "key": "SECRET", "private": false},
	})
	if !strings.Contains(toJSON(refused), `"isError":true`) {
		t.Fatal("MCP could make a hidden variable visible")
	}
	// Shared config: an app config set links to a workspace set, the linked
	// variable is read-only through wm_env and follows edits made with wm_shared.
	call("wm_shared", map[string]any{"action": "create_set", "workspace": "mcp-ws", "name": "dev"}, nil)
	call("wm_shared", map[string]any{"action": "set", "workspace": "mcp-ws", "shared": "dev", "key": "DATABASE_URL", "value": "postgres://one"}, nil)
	call("wm_shared", map[string]any{"action": "link", "app": "demo", "shared": "dev"}, nil)
	call("wm_env", map[string]any{"action": "list"}, &vars)
	linkedValue := func() (string, bool) {
		for _, v := range vars {
			if v.Key == "DATABASE_URL" {
				return v.Value, v.SharedVarID != nil
			}
		}
		return "", false
	}
	if value, shared := linkedValue(); value != "postgres://one" || !shared {
		t.Fatalf("link did not add the shared variable: %+v", vars)
	}
	editShared := send(stdin, out, 12, "tools/call", map[string]any{
		"name": "wm_env", "arguments": map[string]any{"action": "set", "key": "DATABASE_URL", "value": "mine"},
	})
	if !strings.Contains(toJSON(editShared), `"isError":true`) {
		t.Fatal("wm_env edited a shared variable")
	}
	call("wm_shared", map[string]any{"action": "set", "workspace": "mcp-ws", "shared": "dev", "key": "DATABASE_URL", "value": "postgres://two"}, nil)
	call("wm_env", map[string]any{"action": "list"}, &vars)
	if value, _ := linkedValue(); value != "postgres://two" {
		t.Fatalf("a workspace edit did not reach the linked config set: %+v", vars)
	}
	call("wm_shared", map[string]any{"action": "unlink", "app": "demo"}, nil)
	call("wm_env", map[string]any{"action": "list"}, &vars)
	if _, shared := linkedValue(); shared || len(vars) != 1 {
		t.Fatalf("unlink did not remove the shared variable: %+v", vars)
	}

	// Dynamic environment script: saved, read back, kept on a partial update, cleared.
	var script types.EnvProvider
	call("wm_env_script", map[string]any{"action": "set", "command": "node gen.js", "timeout": 60}, &script)
	call("wm_env_script", map[string]any{"action": "get"}, &script)
	if script.Command != "node gen.js" || script.Timeout != 60 {
		t.Fatalf("env script not saved: %+v", script)
	}
	call("wm_env_script", map[string]any{"action": "set", "timeout": 90}, &script)
	call("wm_env_script", map[string]any{"action": "get"}, &script)
	if script.Command != "node gen.js" || script.Timeout != 90 {
		t.Fatalf("a partial update lost the command: %+v", script)
	}
	call("wm_env_script", map[string]any{"action": "set", "workspace": "mcp-ws", "shared": "dev", "command": "node shared.js", "directory": t.TempDir()}, nil)
	call("wm_env_script", map[string]any{"action": "set", "workspace": "mcp-ws", "shared": "dev", "directory": "relative"}, nil)
	call("wm_env_script", map[string]any{"action": "get", "workspace": "mcp-ws", "shared": "dev"}, &script)
	if script.Directory != "relative" {
		t.Fatalf("shared script lost its relative directory: %+v", script)
	}

	call("wm_env_script", map[string]any{"action": "clear"}, &script)
	call("wm_env_script", map[string]any{"action": "get"}, &script)
	if script.Command != "" {
		t.Fatalf("clear did not disable the script: %+v", script)
	}

	var active types.ConfigSet
	call("wm_config", map[string]any{"action": "create", "name": "selected"}, &active)
	for _, kind := range []string{"dev", "prod", "build", "setup"} {
		call("wm_config", map[string]any{
			"action": "save_commands", "kind": kind,
			"commands": []any{map[string]any{"command": "echo selected-" + kind}},
		}, nil)
	}
	// Create an empty active set so a start using it would fail.
	var guiSet types.ConfigSet
	call("wm_config", map[string]any{"action": "create", "name": "gui"}, &guiSet)
	for _, kind := range []string{"dev", "prod", "build", "setup", "run"} {
		ref := "selected"
		if kind == "run" {
			ref = fmt.Sprint(active.ID)
		}
		var status types.StatusEvent
		call("wm_run", map[string]any{"action": kind, "configSet": ref}, &status)
		if status.ConfigSetID != active.ID || !status.Running {
			t.Fatalf("%s used the wrong config set: %+v", kind, status)
		}
		var finished waitResult
		call("wm_wait", map[string]any{"sessionId": status.SessionID, "until": "exit", "timeoutSeconds": 20}, &finished)
		if finished.Reason != "completed" || finished.Status.Running {
			t.Fatalf("%s did not complete: %+v", kind, finished)
		}
		var current types.App
		call("wm_call", map[string]any{"method": "apps.get", "params": map[string]any{"id": app.ID}}, &current)
		if current.ActiveConfigSetID == nil || *current.ActiveConfigSetID != guiSet.ID {
			t.Fatalf("%s changed the active set: %+v", kind, current)
		}
	}

	// Diagnostics collect process output and runner failures without raw logs.
	failing := "echo error: diagnostic-marker; exit 1"
	if runtime.GOOS == "windows" {
		failing = "echo error: diagnostic-marker & exit /b 1"
	}
	call("wm_config", map[string]any{"action": "save_commands", "set": "selected", "kind": "dev", "commands": []any{map[string]any{"command": failing}}}, nil)
	var failedRun types.StatusEvent
	call("wm_run", map[string]any{"action": "dev", "configSet": "selected"}, &failedRun)
	deadlineRun := time.Now().Add(20 * time.Second)
	for failedRun.Running {
		if time.Now().After(deadlineRun) {
			t.Fatal("diagnostic run did not finish")
		}
		time.Sleep(20 * time.Millisecond)
		call("wm_run", map[string]any{"action": "status"}, &failedRun)
	}
	var diagnostics types.DiagnosticsResult
	var failedWait waitResult
	call("wm_wait", map[string]any{"sessionId": failedRun.SessionID, "until": "exit"}, &failedWait)
	if failedWait.Reason != "failed" {
		t.Fatalf("failed run reported as complete: %+v", failedWait)
	}
	call("wm_diagnostics", map[string]any{}, &diagnostics)
	if diagnostics.SessionID != failedRun.SessionID || diagnostics.ErrorGroups < 2 {
		t.Fatalf("diagnostics: %+v", diagnostics)
	}
	marker := int64(0)
	for _, item := range diagnostics.Items {
		if strings.Contains(item.Message, "diagnostic-marker") {
			marker = item.ID
		}
	}
	if marker == 0 {
		t.Fatal("process error was not captured")
	}
	call("wm_diagnostics", map[string]any{"id": marker, "sessionId": diagnostics.SessionID}, &diagnostics)
	if len(diagnostics.Items) != 1 || !strings.Contains(diagnostics.Items[0].Context, "diagnostic-marker") {
		t.Fatal("diagnostic detail omitted context")
	}
	// The same reload method selects the active set for GUI callers, even
	// after MCP ran with an explicit set. Agent reload behavior is unchanged.
	call("wm_config", map[string]any{"action": "save_commands", "set": "gui", "kind": "dev", "commands": []any{map[string]any{"command": "echo gui-active"}}}, nil)
	var guiReload types.StatusEvent
	if err := gui.c.Call(api.MethodRunnerReload, map[string]any{"appID": app.ID}, &guiReload); err != nil {
		t.Fatal(err)
	}
	if guiReload.ConfigSetID != guiSet.ID {
		t.Fatalf("GUI reload retained MCP override: %+v", guiReload)
	}
	for guiReload.Running {
		if time.Now().After(deadlineRun) {
			t.Fatal("GUI reload did not finish")
		}
		time.Sleep(20 * time.Millisecond)
		call("wm_run", map[string]any{"action": "status"}, &guiReload)
	}
	// Parallel servers become ready independently. Waiting for all must return
	// both attributed URLs, while timeout/selected waits leave the servers running.
	frontendCommand := "echo Local: http://localhost:3101/; sleep 6"
	backendCommand := "sleep 1; echo Local: http://localhost:3102/; sleep 5"
	if runtime.GOOS == "windows" {
		frontendCommand = "echo Local: http://localhost:3101/ & ping -n 7 127.0.0.1 > nul"
		backendCommand = "ping -n 2 127.0.0.1 > nul & echo Local: http://localhost:3102/ & ping -n 6 127.0.0.1 > nul"
	}
	call("wm_config", map[string]any{"action": "save_commands", "set": "selected", "kind": "dev", "mode": "parallel", "commands": []any{
		map[string]any{"command": frontendCommand, "label": "frontend"}, map[string]any{"command": backendCommand, "label": "backend"},
	}}, nil)
	var parallel types.StatusEvent
	call("wm_run", map[string]any{"action": "dev", "configSet": "selected"}, &parallel)
	var waited waitResult
	call("wm_wait", map[string]any{"sessionId": parallel.SessionID, "timeoutSeconds": 10}, &waited)
	if waited.Reason != "ready" || len(waited.URLs) != 2 || !waited.Status.Running {
		t.Fatalf("parallel readiness: %+v", waited)
	}
	for _, url := range waited.URLs {
		if url.CommandID == 0 || (url.Label != "frontend" && url.Label != "backend") {
			t.Fatalf("URL attribution: %+v", url)
		}
	}
	call("wm_wait", map[string]any{"sessionId": parallel.SessionID, "commandIds": []int64{parallel.Processes[1].CommandID}, "timeoutSeconds": 2}, &waited)
	if waited.Reason != "ready" || len(waited.URLs) != 1 || waited.URLs[0].Label != "backend" {
		t.Fatalf("selected readiness: %+v", waited)
	}
	call("wm_wait", map[string]any{"sessionId": parallel.SessionID, "until": "exit", "timeoutSeconds": 1}, &waited)
	if waited.Reason != "timeout" || !waited.Status.Running {
		t.Fatalf("wait killed or failed to await parallel servers: %+v", waited)
	}
	call("wm_run", map[string]any{"action": "stop"}, nil)
	call("wm_wait", map[string]any{"sessionId": parallel.SessionID, "until": "exit"}, &waited)
	if waited.Reason != "stopped" || len(waited.URLs) != 0 {
		t.Fatalf("stopped servers: %+v", waited)
	}
	// GUI-only methods are refused to an agent.
	res := send(stdin, out, 5, "tools/call", map[string]any{
		"name": "wm_call", "arguments": map[string]any{"method": "settings.get"},
	})
	if !strings.Contains(toJSON(res), `"isError":true`) {
		t.Errorf("settings.get should be refused to MCP clients: %v", res)
	}
}

func send(w interface{ Write([]byte) (int, error) }, r *bufio.Reader, id int, method string, params any) map[string]any {
	req := map[string]any{"jsonrpc": "2.0", "id": id, "method": method}
	if params != nil {
		req["params"] = params
	}
	b, _ := json.Marshal(req)
	_, _ = w.Write(append(b, '\n'))
	line, err := r.ReadBytes('\n')
	if err != nil {
		return map[string]any{"error": err.Error()}
	}
	var resp map[string]any
	_ = json.Unmarshal(line, &resp)
	return resp
}

func mcpCall(t *testing.T, w interface{ Write([]byte) (int, error) }, r *bufio.Reader, id int, name string, args map[string]any) string {
	t.Helper()
	resp := send(w, r, id, "tools/call", map[string]any{"name": name, "arguments": args})
	if strings.Contains(toJSON(resp), `"isError":true`) {
		t.Fatalf("%s failed: %v", name, resp)
	}
	return toJSON(resp)
}

func toJSON(v any) string {
	b, _ := json.Marshal(v)
	return string(b)
}
