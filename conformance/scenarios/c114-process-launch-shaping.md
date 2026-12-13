# c114 — Process-launch shaping

Scenario kind: process-launch-shaping

Every row drives the real `gudea-platform` launch-shaping types —
`ProcessConfig`, `EnvPolicy`, `ChildSpec` and `ProcessSupervisor` — through
public APIs only. Spawning is exercised through the crate's recording fake
child factory, so no OS process is ever started by these rows; the spec that
would have been launched is read back verbatim (`spawned_specs()`).

## Row DSL

Rows are `<aspect>|<args>`, where the aspect selects what is asserted:

* `env|<tokens>` — environment-policy visibility. `<tokens>` is a
  comma-separated sequence applied **in order**: one base policy token
  (`empty`, `inherit`, `allow`, `allow:K1,K2,...`), then `+KEY` (attempt
  `EnvPolicy::allow(KEY)`) and `?KEY` (probe `EnvPolicy::allows(KEY)`). Keys may
  use the DSL escapes `\0`, `\n`, `\s`.
* `config|<platform>|<argv>|<env>|<wd>` — `ProcessConfig` construction and
  validation. `<argv>` is `;`-separated (`-` means empty), `<wd>` is a path or
  `none`, `<env>` is one of the four base policy tokens above.
* `spec|<platform>|<argv>|<env>|<wd>` — a fresh `ChildSpec` plus the same spec
  after `ChildSpec::with_process_config` layered the config onto it.
* `supervisor|<platform>|<argv>|<env>|<wd>` — `ProcessSupervisor` with the
  config installed via `set_process_template`, then one `ensure_child` spawn
  recorded by `FakeChildFactory`.

Platforms: `linux`, `windows`, `macos`.

## Digest

* `env` → `policy=<final policy>;steps=<typed allow() results>;probes=<key>=<bool>
  at that point in the sequence>;keys=<stable stored order>;validate=<typed result>`.
  Key order comes from the policy's `BTreeSet`, so it is sorted, not insertion
  order.
* `config` → `new=<Ok|typed error>;argv=...;env=...;wd=...;limits=...;plan=<platform>:<enforcement status>;validate=<typed result>`.
* `spec` → `defaults=<env;wd;limits;plan;argv of a fresh ChildSpec>;` then either
  `applied_<field>=...` for every field the config overwrote, or
  `applied=Err(<typed error>)` when the bridge refused an invalid config.
* `supervisor` → `template=<accepted|rejected>;...;spawned=<count>` plus, on a
  successful spawn, the `spawn_*` fields read back from the recorded `ChildSpec`.

## Honest limits of these oracles

* **Environment "resolution" is asserted as policy visibility.** `EnvPolicy::allows`
  is the crate's public statement of what a child would see; the parent-
  environment lookup itself (`resolve_child_env`) is private and is applied only
  by `StdChildFactory` at real spawn time. These rows therefore pin
  deny-by-default `Empty`, allowlist-hit, allowlist-miss and `InheritAll`
  visibility, **not** the value copying done during a real spawn.
* **Limits and the sandbox plan are inert data.** `gudea-platform` documents
  that neither is OS-enforced; the digest reports what the config and spec
  carry (`limits=mem=-,...` when unset, `plan=<platform>:planned-not-applied`)
  and must not be read as enforcement.
* **No real child process is spawned.** The supervisor rows use the recording
  fake factory, which is the crate's own test boundary.

## Environment policy visibility

### Empty, allowlist hits, allowlist misses and inherit-all

Status: verified — real `gudea_platform::process::EnvPolicy` oracle

Result table:

```
an empty policy hides every key :: launch-shaping :: env|empty :: policy=Empty;steps=-;probes=-;keys=-;validate=Ok
an allowlist keeps its keys in sorted order :: launch-shaping :: env|allow,+FOO,+BOO :: policy=AllowList[BOO,FOO];steps=allow("FOO")=Ok;allow("BOO")=Ok;probes=-;keys="BOO","FOO";validate=Ok
a listed key is visible and an unlisted key is not :: launch-shaping :: env|allow:FOO,?FOO,?BAR :: policy=AllowList[FOO];steps=-;probes="FOO"=true;"BAR"=false;keys="FOO";validate=Ok
an empty policy upgrades to an allowlist on allow :: launch-shaping :: env|empty,+HOME,?HOME,?PATH :: policy=AllowList[HOME];steps=allow("HOME")=Ok;probes="HOME"=true;"PATH"=false;keys="HOME";validate=Ok
inherit-all makes every non-empty key visible :: launch-shaping :: env|inherit,?FOO :: policy=InheritAll;steps=-;probes="FOO"=true;keys=-;validate=Ok
an equals sign in a key is rejected :: launch-shaping :: env|allow,+A=B :: policy=AllowList[];steps=allow("A=B")=Err(InvalidEnvKey { key: "A=B", reason: ContainsEquals });probes=-;keys=-;validate=Ok
an empty key is rejected :: launch-shaping :: env|allow,+ :: policy=AllowList[];steps=allow("")=Err(InvalidEnvKey { key: "", reason: EmptyKey });probes=-;keys=-;validate=Ok
inherit-all cannot be narrowed by adding a key :: launch-shaping :: env|inherit,+X :: policy=InheritAll;steps=allow("X")=Err(InvalidEnvKey { key: "X", reason: InheritAllCannotBeNarrowed });probes=-;keys=-;validate=Ok
a control character in a key is rejected :: launch-shaping :: env|allow,+A\nB :: policy=AllowList[];steps=allow("A\nB")=Err(InvalidEnvKey { key: "A\nB", reason: ContainsControlCharacter });probes=-;keys=-;validate=Ok
an empty allowlist allows nothing :: launch-shaping :: env|allow :: policy=AllowList[];steps=-;probes=-;keys=-;validate=Ok
```

## Process config defaults and validation

### Construction is deny-by-default and validation is typed

Status: verified — real `gudea_platform::process::ProcessConfig` oracle

Result table:

```
the defaults are deny by default and the plan is not enforced :: launch-shaping :: config|linux|/bin/true;--flag|empty|none :: new=Ok;argv=/bin/true,--flag;env=Empty;wd=none;limits=mem=-,as=-,cpu=-,files=-,procs=-;plan=linux:planned-not-applied;validate=Ok
the env policy and working dir are stored as data :: launch-shaping :: config|windows|prog|allow:HOME|/srv/gudea :: new=Ok;argv=prog;env=AllowList[HOME];wd=/srv/gudea;limits=mem=-,as=-,cpu=-,files=-,procs=-;plan=windows:planned-not-applied;validate=Ok
an empty argv is rejected :: launch-shaping :: config|linux|-|empty|none :: new=Err(EmptyArgv)
a NUL in an argument is rejected at construction :: launch-shaping :: config|linux|prog;bad\0arg|empty|none :: new=Err(InvalidArgument { index: 1, reason: ContainsNul })
a NUL in the working dir only fails validation :: launch-shaping :: config|linux|prog|empty|bad\0path :: new=Ok;argv=prog;env=Empty;wd=bad\0path;limits=mem=-,as=-,cpu=-,files=-,procs=-;plan=linux:planned-not-applied;validate=Err(InvalidArgument { index: 1, reason: ContainsNul })
a macos plan is also unenforced data :: launch-shaping :: config|macos|prog|inherit|none :: new=Ok;argv=prog;env=InheritAll;wd=none;limits=mem=-,as=-,cpu=-,files=-,procs=-;plan=macos:planned-not-applied;validate=Ok
```

## Child spec shaping

### A fresh spec is closed and the template bridge overwrites every shaping field

`ChildSpec::new` always starts with an empty environment, no working directory,
no limits and the caller-supplied plan (the base plan here is Linux); the
`<working-dir>` segment of the row is therefore visible only through the
`applied_*` fields.

Status: verified — real `gudea_platform::supervisor::ChildSpec` oracle

Result table:

```
a fresh spec is deny by default :: launch-shaping :: spec|linux|prog|empty|none :: defaults=env=Empty;wd=none;limits=mem=-,as=-,cpu=-,files=-,procs=-;plan=linux:planned-not-applied;child_argv=--child-mode 1;applied_env=Empty;applied_wd=none;applied_limits=mem=-,as=-,cpu=-,files=-,procs=-;applied_plan=linux:planned-not-applied;applied_argv=--child-mode 1
the template layers env and working dir onto the spec :: launch-shaping :: spec|linux|prog|allow:HOME,LANG|/srv/gudea :: defaults=env=Empty;wd=none;limits=mem=-,as=-,cpu=-,files=-,procs=-;plan=linux:planned-not-applied;child_argv=--child-mode 1;applied_env=AllowList[HOME,LANG];applied_wd=/srv/gudea;applied_limits=mem=-,as=-,cpu=-,files=-,procs=-;applied_plan=linux:planned-not-applied;applied_argv=--child-mode 1
inherit-all and a Windows path are copied verbatim :: launch-shaping :: spec|windows|prog|inherit|C:\\work :: defaults=env=Empty;wd=none;limits=mem=-,as=-,cpu=-,files=-,procs=-;plan=linux:planned-not-applied;child_argv=--child-mode 1;applied_env=InheritAll;applied_wd=C:\\work;applied_limits=mem=-,as=-,cpu=-,files=-,procs=-;applied_plan=windows:planned-not-applied;applied_argv=--child-mode 1
an invalid template is refused by the spec bridge :: launch-shaping :: spec|linux|prog|empty|bad\0path :: defaults=env=Empty;wd=none;limits=mem=-,as=-,cpu=-,files=-,procs=-;plan=linux:planned-not-applied;child_argv=--child-mode 1;applied=Err(InvalidArgument { index: 1, reason: ContainsNul })
an empty allowlist template keeps the spec closed :: launch-shaping :: spec|macos|prog|allow|none :: defaults=env=Empty;wd=none;limits=mem=-,as=-,cpu=-,files=-,procs=-;plan=linux:planned-not-applied;child_argv=--child-mode 1;applied_env=AllowList[];applied_wd=none;applied_limits=mem=-,as=-,cpu=-,files=-,procs=-;applied_plan=macos:planned-not-applied;applied_argv=--child-mode 1
```

## Supervisor template application

### The installed template reaches the spawned spec, and invalid templates spawn nothing

`set_process_template` validates eagerly, so a rejected template is reported
with `spawned=0` — the failure happens before any spawn attempt. A config that
cannot even be constructed never reaches the supervisor (`config=Err(...)`).

Status: verified — real `ProcessSupervisor` + `FakeChildFactory` oracle

Result table:

```
the supervisor applies the env allowlist and working dir :: launch-shaping :: supervisor|linux|prog|allow:HOME|/srv/gudea :: template=accepted;spawned=1;child_id=1;spawn_env=AllowList[HOME];spawn_wd=/srv/gudea;spawn_limits=mem=-,as=-,cpu=-,files=-,procs=-;spawn_plan=linux:planned-not-applied;spawn_argv=--child-mode 1
a spawned child is deny by default :: launch-shaping :: supervisor|windows|prog|empty|none :: template=accepted;spawned=1;child_id=1;spawn_env=Empty;spawn_wd=none;spawn_limits=mem=-,as=-,cpu=-,files=-,procs=-;spawn_plan=windows:planned-not-applied;spawn_argv=--child-mode 1
the supervisor honours inherit-all :: launch-shaping :: supervisor|linux|prog|inherit|none :: template=accepted;spawned=1;child_id=1;spawn_env=InheritAll;spawn_wd=none;spawn_limits=mem=-,as=-,cpu=-,files=-,procs=-;spawn_plan=linux:planned-not-applied;spawn_argv=--child-mode 1
an invalid template is rejected before spawning :: launch-shaping :: supervisor|linux|prog|empty|bad\0path :: template=rejected;err=InvalidProcessTemplate(InvalidArgument { index: 1, reason: ContainsNul });spawned=0
an unconstructible config never reaches the supervisor :: launch-shaping :: supervisor|linux|-|empty|none :: config=Err(EmptyArgv)
```
