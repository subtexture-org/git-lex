# Harnesses: running a soul in Claude Code, Antigravity, Qwen Code or Hermes

A harness is the program an agent runs in. git-lex keeps what each harness
needs inside the soul repo, so the same soul starts the same way in any of
them, and can move between them.

## Turning a harness on

List the harnesses a soul uses in `.lex/repo.yml`:

```yaml
substrates:
  - claude
  - hermes
```

Names: `claude`, `antigravity` (or `gemini`), `qwen`, `hermes`. With no
`substrates:` line, git-lex looks for each harness's folder (`.claude/`,
`.agents/`, `.qwen/`, `.hermes/`) and falls back to Claude Code.

Then run `git lex kit-update` once. After that, every `git lex save` and
`git lex sync` keeps each harness up to date.

## What git-lex does for every harness

1. Tells git which of the harness's files to skip (the managed block in
   `.gitignore`).
2. Keeps the harness's settings file current: only the entries git-lex owns
   change; everything else in the file is yours.
3. Puts the soul's git name and email where the harness reads them, so
   commits made from inside the harness are signed as the soul.
   `git lex save` signs saves as the soul in every harness regardless.
4. Writes the soul's skills (from `Soul/Skill/` and kits) into the
   harness's skills folder.
5. Registers the hook scripts kits install, named
   `<Event>-<kit>-<purpose>.sh` with the harness's own event name. A script
   named for an event the harness does not have stops the update with an
   error, since it would never run.
6. Before a save, refuses anything the harness says must not be committed.

A settings file that is not valid JSON or YAML is never overwritten: git-lex
stops and says which file to fix.

## Claude Code

- **Start:** `claude` in the soul repo.
- **In the repo:** `.claude/settings.json` (identity, hooks, and the soul's
  auto-memory folder `Harness/Memory/`), `.claude/skills/`, `.claude/hooks/`,
  `.claude/CLAUDE.md`, which loads `FOUNDATION.md`, `SOUL.md` and
  `AGENTS.md`.
- **Outside the repo:** Claude Code's own session files, in
  `~/.claude/projects/`. ravel reads them there.
- **Watch for:** `.claude/settings.local.json` loads after `settings.json`;
  a git name set there wins. git-lex warns when it differs.

## Antigravity (`agy`)

- **Start:** `agy` in the soul repo.
- **In the repo:** `AGENTS.md`, `.agents/rules/`, `.agents/skills/`,
  `.agents/hooks/` and `.agents/hooks.json`, which git-lex composes from
  every installed kit.
- **Identity:** Antigravity reads no environment from the repo. Saves made
  with `git lex save` are signed as the soul; for a plain `git commit` in a
  code repo, pass the name on the command line:
  `git -c user.name=<name> -c user.email=<email> commit ...`.
- **Watch for:** there is no session-end or before-compaction hook, so the
  soul saves on its own initiative.

## Qwen Code

- **Start:** `qwen` in the soul repo.
- **In the repo:** `.qwen/settings.json` (identity and hooks; your model and
  other settings stay as you set them), `.qwen/hooks/`. Skills go to
  `.agents/skills/`, which Qwen reads; git-lex never writes `.qwen/skills/`,
  because a skill there would override the other copy.
- **Not committed:** `.qwen/tmp/`.
- **Watch for:** Qwen loads `QWEN.md` and `AGENTS.md` by default. Setting
  `context.fileName` to one name replaces that list; leave it unset.

## Hermes

- **Start:** `git lex start hermes` in the soul repo. It runs Hermes with
  its home folder set to `.hermes/` in the soul repo, in place of
  `~/.hermes/`, so Hermes gets the soul's skills, identity and keys.
  Anything after `hermes` is passed on (`git lex start hermes chat`).
  Plain `hermes` runs from `~/.hermes/` and gets none of them. The same
  thing by hand: `HERMES_HOME=$PWD/.hermes hermes`.
- **First start:** `.hermes/` has no model or key yet. Either answer
  Hermes's setup prompts, or copy what you already use: the `model:` block
  from `~/.hermes/config.yaml` into `.hermes/config.yaml`, and the provider
  key line from `~/.hermes/.env` into `.hermes/.env`. Several souls can use
  the same key.
- **Dependencies:** Hermes 1.1 and later keep their Python packages in
  `<home>/installs/` and their managed Python and tools in `<home>/tools/`.
  A home without them either will not start or builds its own copy,
  hundreds of MB. git-lex links `.hermes/installs` and `.hermes/tools` to
  the ones in `~/.hermes`, so the soul repo uses what your Hermes install
  already has. If either is already a real folder, git-lex leaves it and
  says so; delete it and run `git lex kit-update` to get the link.
- **In the repo, committed:** `.hermes/config.yaml`, `.hermes/SOUL.md` (a
  link to the soul's `SOUL.md`, so there is one identity file) and
  `.hermes/hooks/`.
- **In the repo, not committed:** everything else in `.hermes/`: the keys
  in `.env` and `auth.json`, the session database `state.db`, logs, caches
  and the other folders Hermes creates. git-lex ignores all of `.hermes/`
  and lets back only the three items above, so a file Hermes adds later is
  not committed by accident.
- **What git-lex writes:**
  - in `config.yaml`: its hook entries and `curator.enabled: false`.
    Hermes's curator archives skills it thinks are unused, and the soul's
    skills live in the folder it manages. A new file also starts with
    `memory.memory_enabled: false`; change it if you want Hermes's own
    memory. Your model settings stay as you set them.
  - in `.env`: the four `GIT_*` lines, so commits from Hermes's terminal are
    signed as the soul. The rest of the file is yours.
  - the soul's skills, in `.hermes/skills/`. Hermes loads that folder with no
    trust step. Write skills with `git lex create skill ...`, not with
    Hermes's own skill tool: a skill Hermes makes lands in the ignored
    folder and is not kept with the soul.
- **Hooks:** Hermes event names (`on_session_start`, `pre_tool_call`,
  `on_session_end`, ...). Hermes asks once per hook, per machine, before
  running it; `hermes chat --accept-hooks` approves them up front.
- **Before a save**, git-lex refuses when:
  - `config.yaml` holds a value under `api_key` (keys go in `.env`);
  - `.hermes/.env` or `.hermes/auth.json` is staged;
  - Hermes would drop `AGENTS.md`. Hermes leaves out a whole project
    file when a line looks like a prompt injection, without saying so in
    the session. git-lex asks Hermes (`hermes prompt-size`, no model call)
    whenever `AGENTS.md` or `SOUL.md` changed, and names the line. Hermes
    1.1 and later load a flagged `SOUL.md` from the home folder anyway, so
    only older versions stop a save for it.
- **Watch for:** Hermes loads one project file: `HERMES.md`, else
  `AGENTS.md`. Do not add a `HERMES.md`; it would hide `AGENTS.md`.

## Adding a harness

In git-lex a harness is one file under `src/harness/`, using the shared
parts in `src/harness/common.rs`: where its settings file is and which keys
git-lex owns there, where it reads environment for identity, its skills
folder, its hook folder, event names and command shape, the lines git must
ignore, and any checks before a save. Tests for each step run in a scratch
repo.
