const ERROR_KIND_MESSAGES: Record<string, string> = {
  invalid_input: "La entrada no es válida",
  budget_exceeded: "Se excedió el límite de costo",
  interrupted: "El job fue interrumpido",
  provider_payment_required: "El proveedor requiere pago",
  provider_rate_limited: "El proveedor limitó las solicitudes",
  provider_unavailable: "El proveedor no está disponible",
  processing_error: "Error de procesamiento",
};

export const VIDEO_JOB_MAX_WAIT_MS = 5 * 60 * 1000;
const VIDEO_JOB_MAX_POLL_DELAY_MS = 30 * 1000;

export function videoJobFailureDetail(result: Record<string, unknown>): string {
  if (typeof result.error_kind !== "string") return "Motivo no informado.";
  const message = ERROR_KIND_MESSAGES[result.error_kind] ?? ERROR_KIND_MESSAGES.processing_error;
  return result.retryable === true
    ? `${message} · se puede reintentar.`
    : `${message}.`;
}

export function videoJobPollDelayMs(serverDelaySeconds: number, remainingMs: number): number {
  const serverDelayMs = Math.max(1, serverDelaySeconds * 1000);
  return Math.max(1, Math.min(serverDelayMs, VIDEO_JOB_MAX_POLL_DELAY_MS, remainingMs));
}

export function videoJobTimedOut(startedAtMs: number, nowMs: number): boolean {
  return nowMs - startedAtMs >= VIDEO_JOB_MAX_WAIT_MS;
}

export function videoSubmitDisabled(submitting: boolean, hasPrice: boolean, authorized: boolean): boolean {
  return submitting || !hasPrice || !authorized;
}
