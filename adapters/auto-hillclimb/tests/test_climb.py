"""A whole climb on the real `hal` program, offline: the model is a local server that answers
with the lessons it was given. Run it from an auto-hillclimb clone with this package installed:

    AUTO_HILLCLIMB_HAL=/path/to/hal python /path/to/test_climb.py
"""

from __future__ import annotations

import asyncio
import json
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from importlib.metadata import entry_points
from pathlib import Path

from auto_hillclimb.adapters.benchmarks.fake import FakeBenchmark
from auto_hillclimb.adapters.proposers.fake import FakeProposer, ScriptedArm
from auto_hillclimb.core.errors import TargetError
from auto_hillclimb.core.types import CaseInput, Climb, Limits, Manifest, Variant
from auto_hillclimb.services.metering import PriceTableMeter, Pricing
from auto_hillclimb.services.report import report_run
from auto_hillclimb.steering.workflow import run_workflow

from auto_hillclimb_hal import lessons


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_: object) -> None:
        pass

    def _send(self, kind: str, body: bytes) -> None:
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self) -> None:
        self._send("application/json", b'{"data": [{"id": "fake"}]}')

    def do_POST(self) -> None:
        req = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        system = "\n".join(str(m["content"]) for m in req["messages"] if m["role"] == "system")
        book = system.split("# Playbook", 1)[1] if "# Playbook" in system else "no lessons"

        def chunk(delta: dict, finish: str | None, **more: object) -> str:
            choice = {"index": 0, "delta": delta, "finish_reason": finish}
            body = {"id": "x", "model": "fake", "choices": [choice], **more}
            return f"data: {json.dumps(body)}\n\n"

        usage = {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110}
        text = chunk({"role": "assistant", "content": book}, None) + chunk({}, "stop", usage=usage)
        self._send("text/event-stream", (text + "data: [DONE]\n\n").encode())


def main() -> None:
    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}/v1"

    work = Path(tempfile.mkdtemp(prefix="hal-climb-"))
    root = work / "harness"
    root.mkdir()
    (root / "playbook.md").write_text("- Answer the question that is asked.\n", "utf-8")
    climb = Climb.model_validate(
        {
            "id": "hal-climb",
            "target": "hal",
            "target_options": {"model": "fake", "backend": "local", "base_url": url},
            "benchmark": "fake",
            "proposer": "fake",
            "reward_id": "criterion_pass_rate",
            "arms_per_epoch": 2,
            "surface": {"kind": "hal", "root": str(root), "include": ["playbook.md"]},
            "budget": {
                "cap_usd": 1.0,
                "max_epochs": 1,
                "case_timeout_s": 60,
                "trials": 2,
                "cell_estimate_usd": 0.01,
            },
        }
    )
    meter = PriceTableMeter({"fake-model": Pricing(1.0, 2.0, 0.0, 0.0)})
    (entry,) = entry_points(group="auto_hillclimb.targets", name="hal")
    target = entry.load()(climb, meter)

    why = Manifest(changes="Ask for citations", provenance="judge feedback: cites fails everywhere")
    proposer = FakeProposer(
        [[ScriptedArm(append={"playbook.md": "- Always cite sources.\n"}, manifest=why)]]
    )
    end = asyncio.run(
        run_workflow(
            climb,
            run_dir=work / "runs" / climb.id,
            target=target,
            benchmark=FakeBenchmark(Path("examples/fake_bench/cases.yaml")),
            proposer=proposer,
            meter=meter,
        )
    )
    report = report_run(work / "runs" / climb.id)
    print(report)
    assert end.kind == "reported" and end.winner_id == "e1-a1", end
    assert "hal_tool_calls" in report

    # What a climb can't use is refused before it runs.
    for bad in ("Be nice.\n", "- x\n" * 31):
        try:
            lessons(bad)
        except TargetError:
            pass
        else:
            raise AssertionError(bad)

    # A run past its deadline is killed, and one that fails says so.
    async def broken() -> None:
        gone = entry.load()(
            climb.model_copy(
                update={"target_options": {**climb.target_options, "base_url": "http://127.0.0.1:9/v1"}}
            ),
            meter,
        )
        folder = work / "broken"
        folder.mkdir()
        case = CaseInput(case_id="c", prompt="hi", workdir=str(folder))
        try:
            await gone.run_case(Variant(arm_id="a", root=str(root)), case, Limits(timeout_s=60))
        except TargetError as e:
            print("refused as expected:", str(e)[:120])
        else:
            raise AssertionError("no model, but no error")

    asyncio.run(broken())
    print("ok")


if __name__ == "__main__":
    main()
