"""DerivEval SDK backend that calls Folio's HTTP memory API (`folio serve`).

Folio stores the events, extracts facts and rules into its Relate graph, keeps derived values
current with its Derive engine, and returns ranked evidence mapped back to source event ids.
DerivEval owns the answer model, prompts, and deterministic scoring.

Standard library only (urllib), so it runs inside DerivEval's own environment.
"""

from __future__ import annotations

import asyncio
import json
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Mapping, Sequence
from typing import Any

from deriveval.sdk import (
    BackendCapabilities,
    BackendContext,
    BackendLifecycle,
    BackendRequirements,
    Event,
    Evidence,
    Query,
    SimpleMemoryBackend,
)


class FolioBackend(SimpleMemoryBackend):
    name = "folio"
    version = "0.1.0"
    capabilities = BackendCapabilities(
        ingest=True,
        retrieve=True,
        top_k=True,
        # Retrieval first extracts any pending events, which writes to the graph.
        read_only_retrieve=False,
        source_event_provenance=True,
        checkpoint=False,
        restore=False,
        retrieve_concurrent=False,
    )
    requirements = BackendRequirements(model_roles=(), env_vars=(), services=("folio-serve",))
    lifecycle = BackendLifecycle(persistent_state=True, idempotent_ingest=True)

    def __init__(self, parameters: Mapping[str, Any]) -> None:
        super().__init__(parameters)
        p = dict(parameters)
        self._base = str(p.get("base_url", "http://127.0.0.1:8788")).rstrip("/")
        self._use_derived = bool(p.get("use_derived", True))
        # Ablations (None = Folio's configured default).
        self._compiler = p.get("compiler")
        self._proactive = p.get("proactive")
        self._extract_rules = bool(p.get("extract_rules", True))
        self._prefix = str(p.get("namespace_prefix", "mdr"))
        self._build_timeout = float(p.get("build_timeout_seconds", 7200))

    # -- HTTP ---------------------------------------------------------------------------------

    def _post(self, path: str, body: object, timeout: float = 600.0) -> Any:
        req = urllib.request.Request(
            self._base + path,
            data=json.dumps(body).encode(),
            headers={"content-type": "application/json"},
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=timeout) as r:
                return json.loads(r.read() or b"{}")
        except urllib.error.HTTPError as e:
            detail = e.read().decode(errors="replace")[:500]
            raise RuntimeError(f"folio {path}: HTTP {e.code}: {detail}") from None

    def _get(self, path: str, timeout: float = 10.0) -> Any:
        with urllib.request.urlopen(self._base + path, timeout=timeout) as r:
            return json.loads(r.read())

    def _session(self, namespace: str) -> str:
        return urllib.parse.quote(f"{self._prefix}-{namespace}", safe="")

    # -- lifecycle ----------------------------------------------------------------------------

    async def setup(self, context: BackendContext) -> None:
        await super().setup(context)
        health = await asyncio.to_thread(self._get, "/health")
        if not health.get("ok"):
            raise RuntimeError(f"folio serve at {self._base} is not healthy")

    async def open_namespace(self, namespace: str, *, fresh: bool) -> None:
        await super().open_namespace(namespace, fresh=fresh)
        if fresh:
            await asyncio.to_thread(self._post, f"/v1/memory/{self._session(namespace)}/reset", {})

    async def ingest(self, events: Sequence[Event], *, namespace: str) -> None:
        body = {
            "events": [
                {"id": e.id, "text": e.text, "occurred_at": e.timestamp, "source": e.session_id}
                for e in events
            ],
            "defer": True,
            "extract_rules": self._extract_rules,
        }
        await asyncio.to_thread(self._post, f"/v1/memory/{self._session(namespace)}/ingest", body)

    async def finalize(self, *, namespace: str) -> None:
        await asyncio.to_thread(
            self._post,
            f"/v1/memory/{self._session(namespace)}/build",
            {"extract_rules": self._extract_rules},
            self._build_timeout,
        )

    async def retrieve(self, query: Query, *, namespace: str, top_k: int) -> Sequence[Evidence]:
        self.validate_top_k(top_k)
        body = {
            "question": query.text,
            "as_of": query.as_of,
            "top_k": top_k,
            "use_derived": self._use_derived,
        }
        if self._compiler is not None:
            body["compiler"] = bool(self._compiler)
        if self._proactive is not None:
            body["proactive"] = bool(self._proactive)
        res = await asyncio.to_thread(
            self._post, f"/v1/memory/{self._session(namespace)}/retrieve", body, self._build_timeout
        )
        out = []
        for it in res.get("items", [])[:top_k]:
            ids = tuple(str(i) for i in it.get("source_event_ids", []) if i)
            out.append(Evidence(text=it["text"], source_event_ids=ids, id=str(it["id"]), score=float(it["score"])))
        return out
