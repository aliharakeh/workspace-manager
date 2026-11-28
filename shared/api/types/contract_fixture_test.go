package types_test

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"testing"

	"workspace-manager/shared/api"
	"workspace-manager/shared/api/types"
)

// Contract fixtures are the JSON the Go encoding produces for every payload
// type: a populated value (every omitempty field set) and the zero value. The
// Rust crate wm-api reads the same files and must round-trip them, which keeps
// the two implementations from drifting.
//
// WM_WRITE_CONTRACT=1 go test ./shared/api/types -run Contract   regenerates
// testdata/contract. Without the variable the test fails when a file is stale.

func ptr[T any](v T) *T { return &v }

func contractValues() map[string]any {
	opts := []types.EnvVarOption{{Label: "local", Value: "http://localhost"}, {Label: "prod", Value: "https://x.io"}}
	app := types.App{
		ID: 7, WorkspaceID: 2, Name: "api", ProjectPath: `C:\code\api`,
		ActiveConfigSetID: ptr(int64(11)), ActiveConfigSetName: ptr("default"),
		ExcludeFromStartAll: true, CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z",
	}
	configSet := types.ConfigSet{
		ID: 11, AppID: 7, Name: "default", SharedSetID: ptr(int64(3)), SharedSetName: ptr("shared"),
		CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z",
	}
	envVar := types.EnvVar{
		ID: 5, ConfigSetID: 11, Key: "URL", Value: "http://localhost", Private: true,
		Options: opts, Selected: "local", SharedVarID: ptr(int64(9)),
		CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z",
	}
	template := types.Template{
		ID: 4, ConfigSetID: 11, FilePath: ".env", Content: "URL={{URL}}", Private: true,
		CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z",
	}
	runCommand := types.RunCommand{
		ID: 1, RunConfigID: 2, Label: ptr("web"), Command: "bun run dev", SortOrder: 3,
		CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z",
	}
	runConfig := types.RunConfig{
		ID: 2, ConfigSetID: 11, Kind: "dev", Name: "Dev", DetectReady: true, Mode: "parallel",
		CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z",
		Commands: []types.RunCommand{runCommand},
	}
	workspace := types.Workspace{
		ID: 2, Name: "Main", Color: ptr("#112233"), LogoPath: `C:\data\logos\logo-1.png`, Pinned: true,
		CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z",
	}
	processState := types.ProcessState{
		CommandID: 1, Label: "web", Command: "bun run dev", Status: "running",
		ExitCode: ptr(int64(0)), PID: ptr(int64(4242)), URLs: []string{"http://localhost:5173"},
	}
	envProvider := types.EnvProvider{Command: "node gen.js", Directory: "scripts", Timeout: 30}
	templateImport := types.ImportTemplateResult{ID: 4, FilePath: ".env", Created: true}
	runInput := types.RunCommandInput{Label: ptr("web"), Command: "bun run dev"}
	aiRun := types.AppAIRunPatch{Mode: ptr("parallel"), Commands: []types.AppAIRunCommand{{Label: ptr("web"), Command: "bun run dev"}}}
	linkState := types.WorktreeLinkState{Path: "node_modules", State: "linked", Message: "ok"}
	bpCmd := types.BlueprintCommand{Label: ptr("init"), Command: "git init"}
	diag := types.Diagnostic{
		ID: 1, CommandID: 2, Severity: "error", Source: "tsc", Message: "boom", File: "a.ts", Line: 3, Column: 4,
		Count: 5, FirstSeen: 6, LastSeen: 7, Revision: 8, Context: "ctx", ContextTruncated: true,
	}
	noteItem := types.NoteItem{Text: "do it", Done: true}
	sharedUsage := types.SharedUsage{AppID: 7, AppName: "api", ConfigSetID: 11, ConfigSetName: "default"}
	sharedSet := types.SharedSet{ID: 3, WorkspaceID: 2, Name: "shared", CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z"}
	sharedVar := types.SharedEnvVar{
		ID: 9, SetID: 3, Key: "URL", Value: "v", Private: true, Options: opts, Selected: "local",
		UsedBy: []types.SharedUsage{sharedUsage}, CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z",
	}
	bundleVar := types.BundleEnvVar{Key: "K", Value: "v", Private: true, Options: opts, Selected: "local", Redacted: true}
	bundleTpl := types.BundleTemplate{FilePath: ".env", Content: "x", Private: true, Redacted: true}
	bundleList := types.BundleCommandList{
		Name: "Dev", DetectReady: ptr(true), Mode: "parallel",
		Commands: []types.BundleCommand{{Label: ptr("web"), Command: "bun run dev"}},
	}
	bundleSet := types.BundleConfigSet{
		EnvProvider: &envProvider, Name: "default", EnvVars: []types.BundleEnvVar{bundleVar},
		Templates: []types.BundleTemplate{bundleTpl}, Commands: map[string]types.BundleCommandList{"dev": bundleList},
		SharedSet: "shared", SharedKeys: []string{"URL"},
	}
	bundleShared := types.BundleSharedSet{EnvProvider: &envProvider, Name: "shared", Vars: []types.BundleEnvVar{bundleVar}}
	bundleApp := types.BundleApp{
		Key: "app1", Name: "api", Path: "api", Absolute: true, ActiveConfigSet: "default",
		ConfigSets: []types.BundleConfigSet{bundleSet}, WorktreeLinks: []string{"node_modules"}, ExcludeFromStartAll: true,
	}
	bundle := types.WorkspaceBundle{
		Format: types.WorkspaceBundleFormat, Version: types.WorkspaceBundleVersion, ExportedAt: "2026-01-02T03:04:05Z",
		Secrets: "placeholder", SourceRoot: `C:\code`,
		Workspace: types.BundleWorkspace{
			Name: "Main", Icon: ptr("data:image/png;base64,AAAA"), Color: ptr("#112233"),
			SharedSets: []types.BundleSharedSet{bundleShared},
		},
		Apps: []types.BundleApp{bundleApp},
	}
	gitWorktree := types.GitWorktree{
		Path: `C:\code\api`, Head: "abc123", Branch: "main", Detached: true, Bare: true, Locked: true,
		Prunable: true, Main: true, Current: true, SharedLinks: []string{".env"},
	}
	gitBranch := types.GitLocalBranch{
		Name: "main", Head: "abc123", Subject: "init", Upstream: "origin/main", Gone: true,
		Ahead: 1, Behind: 2, Worktree: `C:\code\api`, Date: 1700000000,
	}
	copyParts := types.CopyParts{
		RunConfigs: []any{"dev"}, Env: true, Templates: []any{"a"}, Dev: true, Prod: true, Build: true, Setup: true,
	}
	blueprint := types.Blueprint{
		ID: 1, Name: "bp", Description: "d", SampleName: "sample", CreateFolder: true,
		Commands: []types.BlueprintCommand{bpCmd}, CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z",
	}
	cmdDiff := types.ConfigSetCommandDiff{Label: "web", Status: "changed", Left: ptr("a"), Right: ptr("b")}
	importApp := types.WorkspaceImportApp{
		Key: "app1", Name: "api", Folder: `C:\code\api`, FolderMissing: true, ConfigSets: 1, EnvVars: 2,
		Templates: 3, Commands: 4, EmptyEnvVars: 5, EmptyTemplates: 6,
	}
	listening := types.ListeningProcess{Port: 5173, PID: 4242, Name: "node"}

	return map[string]any{
		// api package
		"Event":       api.Event{Type: api.EventDataChanged, App: 7, Data: api.DataChanged{Entity: "app", IDs: []int64{7, 8}}},
		"DataChanged": api.DataChanged{Entity: "app", IDs: []int64{7, 8}},
		"ServerInfo":  api.ServerInfo{Version: "1.2.3", StartedAt: 1700000000, DataDir: `C:\data`, Socket: `C:\data\wmd.sock`},
		"ClientInfo":  api.ClientInfo{Kind: "gui", Name: "workspace-manager", Version: "1.2.3", Token: "tok"},
		"SubscribeInput": api.SubscribeInput{
			Types: []api.EventType{api.EventRunner, api.EventDataChanged}, Apps: []int64{7},
		},
		"Endpoint": api.Endpoint{Addr: "127.0.0.1:5555", Token: "tok"},

		// types.go
		"Workspace":            workspace,
		"App":                  app,
		"ConfigSet":            configSet,
		"EnvVarOption":         opts[0],
		"EnvVar":               envVar,
		"Template":             template,
		"RunCommand":           runCommand,
		"RunConfig":            runConfig,
		"ConfigSetDetail":      types.ConfigSetDetail{ConfigSet: configSet, RunConfigs: []types.RunConfig{runConfig}, EnvVars: []types.EnvVar{envVar}, Templates: []types.Template{template}, DevConfig: &runConfig, ProdConfig: &runConfig, BuildConfig: &runConfig, SetupConfig: &runConfig},
		"PackageScript":        types.PackageScript{Name: "dev", Script: "vite", Command: "bun run dev"},
		"PackageScripts":       types.PackageScripts{HasPackageJSON: true, PackageManager: "bun", Scripts: []types.PackageScript{{Name: "dev", Script: "vite", Command: "bun run dev"}}},
		"CopyParts":            copyParts,
		"ReadyUrlPattern":      types.ReadyUrlPattern{ID: 1, Key: ptr("vite"), Label: "Vite", Pattern: `https?://\S+`, Flags: "i", SortOrder: 2, CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z"},
		"ProcessState":         processState,
		"StatusEvent":          types.StatusEvent{ConfigName: "Dev", DetectReady: true, Type: "status", SessionID: "s1", AppID: 7, Kind: "dev", Worktree: `C:\code\api-wt`, ConfigSetID: 11, Running: true, Processes: []types.ProcessState{processState}, Error: "oops", Ts: 1700000000},
		"LogEvent":             types.LogEvent{Type: "log", AppID: 7, CommandID: 1, Offset: 10, Data: "aGk=", Ts: 1700000000},
		"RunnerOutput":         types.RunnerOutput{SessionID: "s1", Data: "aGk=", End: 2},
		"ListeningProcess":     listening,
		"Editor":               types.Editor{ID: "code", Name: "VS Code"},
		"Ok":                   types.Ok{Ok: true},
		"PortsListResult":      types.PortsListResult{Min: 3000, Max: 9000, Processes: []types.ListeningProcess{listening}},
		"PortsKillResult":      types.PortsKillResult{Ok: true, PID: 4242},
		"ValidatePathResult":   types.ValidatePathResult{Ok: true, Path: `C:\code`, Error: "bad"},
		"PickFolderResult":     types.PickFolderResult{Cancelled: true, Path: `C:\code`},
		"PickFileResult":       types.PickFileResult{Cancelled: true, Path: `C:\code\a`, RelativePath: "a", Content: "x"},
		"ReadAppFileResult":    types.ReadAppFileResult{Ok: true, Content: "x", RelativePath: "a"},
		"ImportTemplateResult": templateImport,
		"ImportEnvResult":      types.ImportEnvResult{Cancelled: true, Path: ".env", Format: ".env", Imported: 2, Vars: []types.EnvVar{envVar}, Template: &templateImport},
		"RunCommandInput":      runInput,

		"WorkspaceCreateInput":       types.WorkspaceCreateInput{Name: "Main", Color: ptr("#112233"), LogoData: ptr("AAAA")},
		"WorkspaceUpdateInput":       types.WorkspaceUpdateInput{Name: ptr("Main"), Color: ptr("#112233"), LogoData: ptr("AAAA")},
		"AppCreateInput":             types.AppCreateInput{Name: "api", ProjectPath: `C:\code\api`},
		"AppUpdateInput":             types.AppUpdateInput{Name: ptr("api"), ProjectPath: ptr(`C:\code\api`), ExcludeFromStartAll: ptr(true)},
		"ConfigSetUpdateInput":       types.ConfigSetUpdateInput{Name: "default"},
		"ConfigSetCreateInput":       types.ConfigSetCreateInput{Name: "x", CopyFromID: ptr(int64(11)), Activate: ptr(true), Parts: &copyParts},
		"ConfigSetActivateResult":    types.ConfigSetActivateResult{ID: 11, AppID: 7, Name: "default", App: app},
		"EnvVarCreateInput":          types.EnvVarCreateInput{Key: "URL", Value: ptr("v"), Private: ptr(true), Options: &opts, Selected: ptr("local")},
		"EnvVarUpdateInput":          types.EnvVarUpdateInput{Key: ptr("URL"), Value: ptr("v"), Private: ptr(true), Options: &opts, Selected: ptr("local")},
		"TemplateCreateInput":        types.TemplateCreateInput{FilePath: ".env", Content: ptr("x"), Private: ptr(true)},
		"TemplateUpdateInput":        types.TemplateUpdateInput{FilePath: ptr(".env"), Content: ptr("x"), Private: ptr(true)},
		"RunConfigSaveInput":         types.RunConfigSaveInput{Name: ptr("Dev"), DetectReady: ptr(true), Mode: ptr("parallel"), Commands: []types.RunCommandInput{runInput}},
		"ReadyUrlPatternCreateInput": types.ReadyUrlPatternCreateInput{Label: "Vite", Pattern: "x", Flags: ptr("i")},
		"ReadyUrlPatternUpdateInput": types.ReadyUrlPatternUpdateInput{Label: ptr("Vite"), Pattern: ptr("x"), Flags: ptr("i")},
		"SettingsSetInput":           types.SettingsSetInput{Key: "k", Value: "v"},
		"FsPickFolderInput":          types.FsPickFolderInput{StartDir: ptr(`C:\code`)},
		"FsPickFileInput":            types.FsPickFileInput{StartDir: ptr(`C:\code`), AppID: ptr(int64(7))},
		"AppAIEnvUpsert":             types.AppAIEnvUpsert{Key: "k", Value: "v"},
		"AppAIEnvPatch":              types.AppAIEnvPatch{Upsert: []types.AppAIEnvUpsert{{Key: "k", Value: "v"}}, Delete: []string{"old"}},
		"AppAITemplatePatch":         types.AppAITemplatePatch{FilePath: ".env", Content: "x"},
		"AppAIRunCommand":            types.AppAIRunCommand{Label: ptr("web"), Command: "bun run dev"},
		"AppAIRunPatch":              aiRun,
		"AppAIPatch": types.AppAIPatch{
			Message: "m", Env: &types.AppAIEnvPatch{Upsert: []types.AppAIEnvUpsert{{Key: "k", Value: "v"}}, Delete: []string{"old"}},
			Templates: []types.AppAITemplatePatch{{FilePath: ".env", Content: "x"}}, Dev: &aiRun, Prod: &aiRun, Build: &aiRun,
		},
		"GitWorktree":          gitWorktree,
		"GitLocalBranch":       gitBranch,
		"GitInfo":              types.GitInfo{IsRepo: true, Worktrees: []types.GitWorktree{gitWorktree}, Branches: []string{"main"}, LocalBranches: []types.GitLocalBranch{gitBranch}},
		"GitWorktreeAddInput":  types.GitWorktreeAddInput{Path: `C:\code\wt`, Branch: "feat", NewBranch: true, Base: "main", LinkShared: true, Links: []string{".env"}},
		"GitPullResult":        types.GitPullResult{Output: "ok", Path: `C:\code\api`, Conflicts: []string{`C:\code\api\a`}},
		"GitOutput":            types.GitOutput{Output: "ok"},
		"GitWorktreeAddResult": types.GitWorktreeAddResult{Path: `C:\code\wt`, Links: []types.WorktreeLinkState{linkState}},
		"WorktreeLinkState":    linkState,
		"BlueprintCommand":     bpCmd,
		"Blueprint":            blueprint,
		"BlueprintInput":       types.BlueprintInput{Name: "bp", Description: "d", SampleName: "sample", CreateFolder: true, Commands: []types.BlueprintCommand{bpCmd}},
		"BlueprintRunInput": types.BlueprintRunInput{
			RunID: "r1", BlueprintID: 1, WorkspaceID: 2, Name: "api", ParentPath: `C:\code`, FolderName: "api",
			CreateFolder: true, AskOnError: true,
		},
		"BlueprintRunResult":   types.BlueprintRunResult{App: app, Warning: "careful"},
		"BlueprintLogEvent":    types.BlueprintLogEvent{RunID: "r1", Stream: "data", Text: "t", Data: "aGk=", Ts: 1700000000},
		"TemplateRenderInput":  types.TemplateRenderInput{ConfigSetID: 11, Content: "x"},
		"TemplateRenderResult": types.TemplateRenderResult{Content: "x"},

		// compare.go
		"ConfigSetEnvDiff":         types.ConfigSetEnvDiff{Key: "K", Status: "different", Left: ptr("a"), Right: ptr("b"), Redacted: true, LeftShared: true, RightShared: true},
		"ConfigSetTemplateDiff":    types.ConfigSetTemplateDiff{FilePath: ".env", Status: "different", Left: ptr("a"), Right: ptr("b"), Redacted: true},
		"ConfigSetCommandDiff":     cmdDiff,
		"ConfigSetCommandListDiff": types.ConfigSetCommandListDiff{Name: "Dev", Kind: "dev", LeftMode: "parallel", RightMode: "sequential", Status: "different", Commands: []types.ConfigSetCommandDiff{cmdDiff}},
		"ConfigSetCompare": types.ConfigSetCompare{
			Left: configSet, Right: configSet,
			Env:       []types.ConfigSetEnvDiff{{Key: "K", Status: "same", Left: ptr("a"), Right: ptr("a")}},
			Templates: []types.ConfigSetTemplateDiff{{FilePath: ".env", Status: "same", Left: ptr("a"), Right: ptr("a")}},
			Commands:  []types.ConfigSetCommandListDiff{{Name: "Dev", Kind: "dev", Status: "same", Commands: []types.ConfigSetCommandDiff{cmdDiff}}},
		},

		// diagnostics.go
		"Diagnostic":       diag,
		"DiagnosticsQuery": types.DiagnosticsQuery{AppID: 7, SessionID: "s1", CommandID: 2, Severity: "error", Cursor: 3, Limit: 50, ID: 4},
		"DiagnosticsResult": types.DiagnosticsResult{
			AppID: 7, SessionID: "s1", ConfigSetID: 11, Kind: "dev", Items: []types.Diagnostic{diag}, ErrorGroups: 1,
			WarningGroups: 2, Occurrences: 3, NextCursor: 4, HasMore: true, Dropped: 5, InputTruncated: true,
			PersistenceError: "disk", Detection: "on",
		},

		// envprovider.go, notes.go
		"EnvProvider":   envProvider,
		"NoteItem":      noteItem,
		"Note":          types.Note{ID: 1, AppID: 7, Title: "t", Content: "c", Items: []types.NoteItem{noteItem}, ImagePath: `C:\data\notes\a.png`, CreatedAt: "2026-01-02T03:04:05Z", UpdatedAt: "2026-01-03T03:04:05Z"},
		"NoteSaveInput": types.NoteSaveInput{Title: "t", Content: "c", Items: []types.NoteItem{noteItem}, ImageData: ptr("AAAA")},

		// shared.go
		"SharedSet":       sharedSet,
		"SharedUsage":     sharedUsage,
		"SharedEnvVar":    sharedVar,
		"SharedSetDetail": types.SharedSetDetail{SharedSet: sharedSet, Vars: []types.SharedEnvVar{sharedVar}},
		"SharedLinkInput": types.SharedLinkInput{SharedSetID: 3, Replace: true},

		// workspacerun.go
		"WorkspaceRunAppResult": types.WorkspaceRunAppResult{AppID: 7, Name: "api", Status: types.WorkspaceRunSkipped, Message: "why"},
		"WorkspaceRunResult":    types.WorkspaceRunResult{WorkspaceID: 2, Results: []types.WorkspaceRunAppResult{{AppID: 7, Name: "api", Status: types.WorkspaceRunStarted}}},

		// workspaceio.go
		"WorkspaceExportOptions":    types.WorkspaceExportOptions{Secrets: types.SecretsExclude},
		"WorkspaceBundle":           bundle,
		"BundleWorkspace":           bundle.Workspace,
		"BundleSharedSet":           bundleShared,
		"BundleApp":                 bundleApp,
		"BundleConfigSet":           bundleSet,
		"BundleEnvVar":              bundleVar,
		"BundleTemplate":            bundleTpl,
		"BundleCommandList":         bundleList,
		"BundleCommand":             types.BundleCommand{Label: ptr("web"), Command: "bun run dev"},
		"WorkspaceImportOptions":    types.WorkspaceImportOptions{Name: "n", BaseFolder: `C:\code`, Folders: map[string]string{"app1": `C:\code\api`}, DryRun: true},
		"WorkspaceImportApp":        importApp,
		"WorkspaceImportResult":     types.WorkspaceImportResult{WorkspaceID: 2, Name: "Main", DryRun: true, Apps: []types.WorkspaceImportApp{importApp}, AppIDs: []int64{7}},
		"WorkspaceExportFileResult": types.WorkspaceExportFileResult{Path: `C:\x.json`, Cancelled: true, Apps: 2, Secrets: "placeholder"},
		"WorkspaceBundleFileResult": types.WorkspaceBundleFileResult{Path: `C:\x.json`, Cancelled: true, Bundle: &bundle},
	}
}

func marshalFixture(v any) []byte {
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if err := enc.Encode(v); err != nil {
		panic(err)
	}
	return buf.Bytes()
}

func TestContractFixtures(t *testing.T) {
	root := filepath.Join("..", "..", "..", "testdata", "contract")
	write := os.Getenv("WM_WRITE_CONTRACT") == "1"
	if write {
		if err := os.MkdirAll(root, 0o755); err != nil {
			t.Fatal(err)
		}
	} else if _, err := os.Stat(root); err != nil {
		t.Skip("no contract fixtures (set WM_WRITE_CONTRACT=1 to write them)")
	}

	values := contractValues()
	names := make([]string, 0, len(values))
	for name := range values {
		names = append(names, name)
	}
	sort.Strings(names)

	want := map[string]bool{}
	for _, name := range names {
		v := values[name]
		zero := zeroValue(v)
		for file, val := range map[string]any{name + ".json": v, name + ".zero.json": zero} {
			want[file] = true
			data := marshalFixture(val)
			path := filepath.Join(root, file)
			if write {
				if err := os.WriteFile(path, data, 0o644); err != nil {
					t.Fatal(err)
				}
				continue
			}
			got, err := os.ReadFile(path)
			if err != nil {
				t.Errorf("%s: %v (regenerate with WM_WRITE_CONTRACT=1)", file, err)
				continue
			}
			if !bytes.Equal(bytes.ReplaceAll(got, []byte("\r\n"), []byte("\n")), data) {
				t.Errorf("%s is stale (regenerate with WM_WRITE_CONTRACT=1)", file)
			}
		}
	}

	entries, err := os.ReadDir(root)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range entries {
		if filepath.Ext(e.Name()) != ".json" {
			continue
		}
		if !want[e.Name()] {
			if write {
				_ = os.Remove(filepath.Join(root, e.Name()))
			} else {
				t.Errorf("%s has no Go value any more", e.Name())
			}
		}
	}
}

// zeroValue is the zero value of v's type with every nil slice and map turned
// into an empty one. Go would encode a nil slice as null, but a well-behaved
// daemon sends [] and a Rust one cannot tell the two apart; both ends accept
// null on input (the Rust contract test checks that separately).
func zeroValue(v any) any {
	p := reflect.New(reflect.TypeOf(v))
	initEmpty(p.Elem())
	return p.Elem().Interface()
}

func initEmpty(v reflect.Value) {
	switch v.Kind() {
	case reflect.Struct:
		for i := 0; i < v.NumField(); i++ {
			if v.Field(i).CanSet() {
				initEmpty(v.Field(i))
			}
		}
	case reflect.Slice:
		if v.IsNil() {
			v.Set(reflect.MakeSlice(v.Type(), 0, 0))
		}
	case reflect.Map:
		if v.IsNil() {
			v.Set(reflect.MakeMap(v.Type()))
		}
	}
}
