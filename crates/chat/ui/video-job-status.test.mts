import assert from "node:assert/strict";
import test from "node:test";
import { videoJobFailureDetail, videoJobPollDelayMs, videoJobTimedOut, videoSubmitDisabled } from "./video-job-status.ts";

test("shows a safe Spanish reason and retry hint from the Platform AI contract", () => {
  assert.equal(
    videoJobFailureDetail({ error_kind: "provider_unavailable", retryable: true }),
    "El proveedor no está disponible · se puede reintentar.",
  );
});

test("maps a known cost refusal to a Spanish reason", () => {
  assert.equal(
    videoJobFailureDetail({ error_kind: "budget_exceeded" }),
    "Se excedió el límite de costo.",
  );
});

test("does not display an unrecognized service error kind", () => {
  assert.equal(videoJobFailureDetail({ error_kind: "provider-secret-detail" }), "Error de procesamiento.");
});

test("states when the service omitted its failure reason", () => {
  assert.equal(videoJobFailureDetail({ state: "failed" }), "Motivo no informado.");
});

test("caps the client's wait between external job polls at 30 seconds", () => {
  assert.equal(videoJobPollDelayMs(300, 300_000), 30_000);
});

test("does not sleep past the five-minute job deadline", () => {
  assert.equal(videoJobPollDelayMs(30, 2_000), 2_000);
});

test("the local job deadline trips at five minutes", () => {
  assert.equal(videoJobTimedOut(1_000, 300_999), false);
  assert.equal(videoJobTimedOut(1_000, 301_000), true);
});

test("prevents starting a video job while its upload is in progress", () => {
  assert.equal(videoSubmitDisabled(true, true, true), true);
  assert.equal(videoSubmitDisabled(false, false, true), true);
  assert.equal(videoSubmitDisabled(false, true, false), true);
  assert.equal(videoSubmitDisabled(false, true, true), false);
});
