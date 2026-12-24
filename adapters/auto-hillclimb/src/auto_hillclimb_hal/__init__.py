"""HAL as a target for auto-hillclimb (https://github.com/interstellarninja/auto-hillclimb).

What a climb may change is one file, ``playbook.md``: the lessons HAL adds to its own
instructions, one per line starting with ``- ``. Each case is one unattended ``hal -p`` run in
the case's folder, with a throwaway profile, so nothing of yours is read or changed. HAL
sandboxes its own shell commands with bubblewrap; the adapter refuses to run without it.
"""

from __future__ import annotations

import asyncio
import json
import os
import shutil
import signal
import tempfile
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any, Final

from auto_hillclimb.adapters.common.options import number_option, refuse_unknown, text_option
from auto_hillclimb.adapters.common.trace import (
    TraceWriter,
    environment_secrets,
    read_trace,
    trace_file,
    trajectory_facts,
    with_own_facts,
)
from auto_hillclimb.adapters.common.variant import apply_arm, refuse_unless_base
from auto_hillclimb.core.errors import ClimbRefused, TargetError
from auto_hillclimb.core.ports import Meter, TargetAdapter
from auto_hillclimb.core.types import (
    Arm,
    CaseInput,
    Climb,
    Limits,
    RunOutcome,
    Surface,
    UsageRow,
    Variant,
)

__all__ = ["PLAYBOOK", "HalTarget", "create", "lessons"]

PLAYBOOK: Final = "playbook.md"
#: The same limits as `hal improve`: every lesson is sent with every request.
MAX_LESSONS: Final = 30
MAX_CHARS: Final = 4_000
OUTPUT_DIR: Final = "output"
#: Passed on to HAL when set; nothing else of the environment is, apart from PATH and HOME.
KEYS: Final = ("ANTHROPIC_API_KEY", "OPENAI_API_KEY")


def lessons(text: str) -> list[str]:
    """The lessons HAL reads from a playbook. Any other line is refused, because HAL would
    ignore it and the climb would measure nothing."""
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    stray = [line for line in lines if not line.startswith("- ")]
    if stray:
        raise TargetError(f"{PLAYBOOK}: every line is a lesson starting with '- ', not: {stray[0][:80]}")
    if len(lines) > MAX_LESSONS or len(text) > MAX_CHARS:
        raise TargetError(f"{PLAYBOOK} is over {MAX_LESSONS} lessons or {MAX_CHARS} characters")
    return [line[2:].strip() for line in lines]


class _Events:
    """Reads `hal -p --json`: one event per line."""

    def __init__(self, trace: TraceWriter) -> None:
        self.trace = trace
        self.usage: list[UsageRow] = []
        self.cost = 0.0
        self.answer = ""
        self.end: Mapping[str, Any] | None = None
        self.tools = 0
        self.tool_errors = 0

    def line(self, raw: bytes) -> None:
        try:
            e = json.loads(raw)
        except ValueError:
            return
        if not isinstance(e, dict):
            return
        kind = e.get("type")
        if kind == "assistant":
            self.answer = str(e.get("text") or "") or self.answer
            self.trace.write("text", {"text": str(e.get("text") or "")})
        elif kind == "tool_started":
            self.tools += 1
            self.trace.write(
                "tool_use",
                {"name": str(e.get("name")), "id": str(e.get("id")), "input": {"summary": str(e.get("summary"))}},
            )
        elif kind == "tool_finished":
            self.tool_errors += bool(e.get("is_error"))
            self.trace.write(
                "tool_result",
                {
                    "name": str(e.get("name")),
                    "id": str(e.get("id")),
                    "is_error": bool(e.get("is_error")),
                    "output": str(e.get("preview") or ""),
                },
            )
        elif kind == "usage":
            u = e.get("usage") or {}
            row = UsageRow(
                model=str(e.get("model")),
                input_tokens=int(u.get("input_tokens") or 0),
                output_tokens=int(u.get("output_tokens") or 0),
                cached_input_tokens=int(u.get("cache_read_input_tokens") or 0),
                cache_write_tokens=int(u.get("cache_creation_input_tokens") or 0),
            )
            self.usage.append(row)
            self.cost = float(e.get("session_cost_usd") or self.cost)
            self.trace.write("call", row.model_dump())
        elif kind == "end":
            self.end = e


class HalTarget:
    def __init__(
        self,
        surface: Surface,
        *,
        model: str,
        backend: str = "anthropic",
        base_url: str | None = None,
        effort: str | None = None,
        command: Sequence[str] = ("hal",),
        max_agent_cost_usd: float | None = None,
        environ: Mapping[str, str] | None = None,
    ) -> None:
        self._surface = surface
        self._model = model
        self._backend = backend
        self._base_url = base_url
        self._effort = effort
        self._command = tuple(command)
        self._max_cost = max_agent_cost_usd
        self._environ = os.environ if environ is None else environ

    def surface(self) -> Surface:
        return self._surface

    async def build(self, base: Path, arm: Arm, dest: Path) -> Variant:
        apply_arm(base, arm, dest)
        refuse_unless_base(arm, lambda: self._check(dest))
        return Variant(arm_id=arm.id, root=str(dest))

    def _check(self, root: Path) -> None:
        path = root / PLAYBOOK
        if not path.is_file():
            raise TargetError(f"{PLAYBOOK} is missing (it may be empty)")
        lessons(path.read_text("utf-8"))

    async def preflight(self, variant: Variant) -> None:
        self._check(Path(variant.root))
        if shutil.which(self._command[0], path=self._environ.get("PATH")) is None:
            raise TargetError(f"{self._command[0]} is not installed", usage=())
        if shutil.which("bwrap", path=self._environ.get("PATH")) is None:
            raise TargetError("HAL needs bubblewrap to run unattended", usage=())

    def _env(self, root: Path) -> dict[str, str]:
        env = {k: self._environ[k] for k in ("PATH", "HOME", "LANG", *KEYS) if k in self._environ}
        for var, name in (
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_CACHE_HOME", "cache"),
            ("HAL_ECO_DIR", "eco"),
        ):
            env[var] = str(root / name)
        env["HAL_FINDINGS_DB"] = str(root / "findings.db")
        return env

    def _argv(self, variant: Variant, task: str, workdir: Path, limits: Limits) -> list[str]:
        caps = [c for c in (limits.max_cost_usd, self._max_cost) if c is not None]
        return [
            *self._command,
            # One argument, so a task that starts with "-" stays a task.
            f"--print={task}",
            "--json",
            "--mode=auto",
            "--unverified",
            "--engine=hal",
            f"--playbook={Path(variant.root) / PLAYBOOK}",
            f"--cwd={workdir}",
            f"--backend={self._backend}",
            f"--model={self._model}",
            *([f"--base-url={self._base_url}"] if self._base_url else []),
            *([f"--effort={self._effort}"] if self._effort else []),
            *([f"--budget={min(caps)}"] if caps else []),
        ]

    async def run_case(self, variant: Variant, case: CaseInput, limits: Limits) -> RunOutcome:
        if case.container is not None:
            raise TargetError("the hal target runs on this machine only, not in a container", usage=())
        workdir = Path(case.workdir).resolve()
        output = workdir / OUTPUT_DIR
        output.mkdir(parents=True, exist_ok=True)
        task = "\n\n".join(t for t in (case.context, case.prompt) if t)
        if case.files:
            task += "\n\nFiles for this task: " + ", ".join(case.files)
        task += f"\n\nPut any file you are asked to deliver in {OUTPUT_DIR}/."
        trace = TraceWriter(trace_file(workdir), environment_secrets(self._environ))
        seen = _Events(trace)
        with tempfile.TemporaryDirectory(prefix="ahc-hal-") as tmp:
            errors = Path(tmp) / "stderr"
            with errors.open("wb") as err:
                child = await asyncio.create_subprocess_exec(
                    *self._argv(variant, task, workdir, limits),
                    cwd=workdir,
                    env=self._env(Path(tmp)),
                    stdin=asyncio.subprocess.DEVNULL,
                    stdout=asyncio.subprocess.PIPE,
                    stderr=err,
                    start_new_session=True,
                    limit=16 * 1024 * 1024,
                )
            try:
                assert child.stdout is not None
                async for line in child.stdout:
                    seen.line(line)
                code = await child.wait()
            finally:
                # Also when the engine cancels at the deadline: the whole session goes.
                try:
                    os.killpg(child.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                await child.wait()
                if seen.end is None:
                    trace.write("outcome", {"status": "cancelled"})
                    trace.close()
            why = errors.read_text("utf-8", "replace").strip()[-300:]
        if seen.end is None or seen.end.get("reason") == "Error":
            detail = str((seen.end or {}).get("detail") or why or f"exit {code}")
            if seen.end is not None:
                trace.close()
            # With no call seen, nobody can say what was spent.
            raise TargetError(f"hal failed: {detail[:300]}", usage=tuple(seen.usage) or None)
        trace.write("result", {"text": seen.answer, "exit_code": code})
        trace.close()
        files = sorted(str(p) for p in output.rglob("*") if p.is_file() and not p.is_symlink())
        path = trace_file(workdir)
        facts = with_own_facts(
            trajectory_facts(read_trace(path)),
            {
                "hal_end": str(seen.end.get("reason")),
                "hal_tool_calls": seen.tools,
                "hal_tool_errors": seen.tool_errors,
            },
        )
        # A local model costs nothing. HAL reports 0 for a model it has no price for; then
        # the engine's own price table decides.
        cost = seen.cost if seen.cost > 0 or self._backend == "local" else None
        return RunOutcome(
            output=seen.answer,
            artifacts=tuple(files),
            usage=tuple(seen.usage),
            cost_usd=cost,
            trace_path=str(path),
            facts=facts,
        )

    async def close(self, variant: Variant) -> None:
        return None


def create(climb: Climb, meter: Meter) -> TargetAdapter:
    """``target: hal`` with ``target_options: {model, backend, base_url, effort,
    max_agent_cost_usd}``. AUTO_HILLCLIMB_HAL names another ``hal`` program."""
    options = climb.target_options
    refuse_unknown(
        options,
        ("model", "backend", "base_url", "effort", "max_agent_cost_usd"),
        "target_options",
        "hal",
    )
    stray = sorted(set(climb.surface.include) - {PLAYBOOK})
    if stray:
        raise ClimbRefused(f"the hal surface is {PLAYBOOK}; not: {', '.join(stray)}")
    text = {k: str(options[k]) for k in ("base_url", "effort") if options.get(k)}
    backend = str(options.get("backend") or "anthropic")
    if backend not in ("anthropic", "local"):
        raise ClimbRefused("target_options.backend is anthropic or local")
    return HalTarget(
        climb.surface,
        model=text_option(options, "model", "target_options.model names the model HAL runs on"),
        backend=backend,
        base_url=text.get("base_url"),
        effort=text.get("effort"),
        command=(os.environ.get("AUTO_HILLCLIMB_HAL") or "hal",),
        max_agent_cost_usd=number_option(
            options.get("max_agent_cost_usd"), "target_options.max_agent_cost_usd"
        ),
    )
