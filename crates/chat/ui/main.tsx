import React, { useEffect, useMemo, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { LumiPanel, type HostCommand, type HostStatus, type PanelHost, type ProgressEvent } from "panel";
import { VIDEO_JOB_MAX_WAIT_MS, videoJobFailureDetail, videoJobPollDelayMs, videoJobTimedOut, videoSubmitDisabled } from "./video-job-status";
import "tokens/src/tokens.css";
import "panel/src/panel.css";
import "./style.css";

declare global {
  interface Window {
    __TAURI__: {
      core: { invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> };
      event: {
        listen<T>(event: string, handler: (event: { payload: T }) => void): Promise<() => void>;
      };
    };
  }
}

const { invoke } = window.__TAURI__.core;
type MediaTrack = { codec: string | null; width: number | null; height: number | null; frameRate: string | null; language: string | null; title: string | null };
type LocalVideo = {
  path: string; name: string; sizeBytes: number; contentType: string; durationSeconds: number;
  media: { container: string | null; title: string | null; creationTime: string | null; videoTracks: MediaTrack[]; audioTracks: MediaTrack[]; subtitleTrackCount: number };
};
type VideoJob = { jobId: string; pollAfterSeconds: number; estimateUsd: string };

function formatDuration(totalSeconds: number): string {
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours) return `${hours} h ${minutes} min`;
  if (minutes) return `${minutes} min ${seconds} s`;
  return `${seconds} s`;
}

function Chat() {
  const [platformAiAllowed, setPlatformAiAllowed] = useState(true);
  const [mutationsAllowed, setMutationsAllowed] = useState(false);
  const [dragging, setDragging] = useState(false);
  const [videoOverlayOpen, setVideoOverlayOpen] = useState(false);
  const [stagedVideo, setStagedVideo] = useState<LocalVideo | null>(null);
  const [estimate, setEstimate] = useState<Record<string, unknown> | null>(null);
  const [maxPrice, setMaxPrice] = useState("");
  const [videoStatus, setVideoStatus] = useState("");
  const [compressing, setCompressing] = useState(false);
  const [videoPlan, setVideoPlan] = useState("");
  const [videoJobId, setVideoJobId] = useState("");
  const [videoPaused, setVideoPaused] = useState(false);
  const [videoTimedOut, setVideoTimedOut] = useState(false);
  const [videoSubmitting, setVideoSubmitting] = useState(false);
  const videoSubmittingRef = useRef(false);
  const [notice, setNotice] = useState("");
  const permissions = useRef({ platformAi: true, mutations: false });
  const videoJobStartedAt = useRef<number | null>(null);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void getCurrentWindow().onDragDropEvent((event) => {
      const payload = event.payload;
      if (payload.type === "enter" || payload.type === "over") {
        setDragging(true);
        setVideoOverlayOpen(true);
      } else if (payload.type === "leave") {
        setDragging(false);
        if (!stagedVideo) setVideoOverlayOpen(false);
      } else {
        setDragging(false);
        const path = payload.paths[0];
        if (path) {
          if (videoJobId) {
            setNotice("Espera a que termine el job de video actual antes de agregar otro.");
            setVideoOverlayOpen(true);
            return;
          }
          setVideoStatus("Leyendo duración, pistas de audio y metadatos localmente…");
          void invoke<LocalVideo>("inspect_video", { path }).then((video) => {
            setStagedVideo(video);
            setVideoOverlayOpen(true);
            setEstimate(null);
            setMaxPrice("");
            setVideoPlan("");
            setVideoJobId("");
            setVideoPaused(false);
            setVideoTimedOut(false);
            setVideoStatus("");
            setNotice("");
          }).catch((error) => {
            setVideoOverlayOpen(true);
            setStagedVideo(null);
            setEstimate(null);
            setVideoPlan("");
            setVideoJobId("");
            setVideoPaused(false);
            setVideoTimedOut(false);
            setVideoStatus("");
            setNotice(typeof error === "string" ? error : "No se pudo abrir ese video.");
          });
        }
      }
    }).then((stop) => { if (active) unlisten = stop; else stop(); });
    return () => { active = false; unlisten?.(); };
  }, [videoJobId, stagedVideo]);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void window.__TAURI__.event.listen<{ phase: string; completed: number; total: number }>("lumi-video-progress", ({ payload }) => {
      if (active && payload.phase === "upload") setVideoStatus(`Cargando video: ${payload.completed}/${payload.total} partes`);
    }).then((stop) => { if (active) unlisten = stop; else stop(); });
    return () => { active = false; unlisten?.(); };
  }, []);

  const commands = useMemo<HostCommand[]>(() => [
    {
      name: "autorizar",
      aliases: ["consentir"],
      line: "Permite o bloqueia o envío de mensajes a Platform AI en esta sesión.",
      usage: "/autorizar off",
      kind: "action",
      async run(args) {
        const choice = args.trim().toLowerCase();
        if (choice !== "off") return "Platform AI está autorizada al iniciar la sesión. Usa /autorizar off para bloquear solicitudes nuevas.";
        permissions.current.platformAi = false;
        setPlatformAiAllowed(false);
        return "Autorización retirada; no iniciaré solicitudes nuevas. Un job de video que ya empezó puede seguir procesándose y cobrarse hasta el límite que aceptaste.";
      },
    },
    {
      name: "acciones",
      aliases: ["mutaciones"],
      line: "Permite o bloquea acciones que cambien el equipo o la página en esta sesión.",
      usage: "/acciones on|off",
      kind: "action",
      async run(args) {
        const choice = args.trim().toLowerCase();
        if (choice !== "on" && choice !== "off") return "Usa /acciones on para permitir cambios o /acciones off para mantenerlos bloqueados.";
        permissions.current.mutations = choice === "on";
        setMutationsAllowed(choice === "on");
        return choice === "on" ? "Acciones de cambio permitidas para esta sesión." : "Acciones de cambio bloqueadas.";
      },
    },
  ], []);

  const host = useMemo<PanelHost>(
    () => ({
      capabilities: { stop: true, capture: false, voice: false },
      commands,
      commandAliases: { help: ["ayuda"], new: ["nuevo"], stop: ["parar"] },
      status: () => invoke<HostStatus>("chat_status"),
      onProgress(listener) {
        let active = true;
        const listening = window.__TAURI__.event.listen<ProgressEvent>("lumi-progress", (event) => {
          if (active) listener(event.payload);
        });
        return () => {
          active = false;
          void listening.then((unsubscribe) => unsubscribe());
        };
      },
      stop: () => invoke<void>("stop_mission"),
      async send(text) {
        const authorization = permissions.current;
        if (!authorization.platformAi) return { kind: "failure", code: "host.platform_ai_consent_required" };
        try {
          const result = await invoke<string>("submit_mission", {
            objective: text,
            allowMutations: authorization.mutations,
            authorizePlatformAi: authorization.platformAi,
          });
          return { kind: "text", text: result };
        } catch (error) {
          return { kind: "failure", code: typeof error === "string" ? error : "host.mission_failed" };
        }
      },
    }),
    [commands],
  );

  async function estimateSelectedVideo() {
    if (!stagedVideo) return;
    setVideoStatus("Consultando estimación de costo…");
    setNotice("");
    setEstimate(null);
    setVideoPlan("");
    try {
      const result = await invoke<Record<string, unknown>>("estimate_video", {
        path: stagedVideo.path,
        authorizePlatformAi: permissions.current.platformAi,
      });
      setEstimate(result);
      setVideoStatus("");
    } catch (error) {
      setVideoStatus("");
      setNotice(typeof error === "string" ? error : "No se pudo obtener la estimación.");
    }
  }

  async function compressSelectedVideo() {
    if (!stagedVideo || compressing || stagedVideo.name.includes("-lumi-compressed-")) return;
    setCompressing(true);
    setVideoStatus("Reduciendo el tamaño en este equipo; el original se conserva…");
    setNotice("");
    setEstimate(null);
    setVideoPlan("");
    try {
      const result = await invoke<{ path: string; originalSizeBytes: number; compressedSizeBytes: number }>("compress_video", {
        path: stagedVideo.path,
      });
      const compressed = await invoke<LocalVideo>("inspect_video", { path: result.path });
      setStagedVideo(compressed);
      const saved = result.originalSizeBytes > 0
        ? Math.round((1 - result.compressedSizeBytes / result.originalSizeBytes) * 100)
        : 0;
      const outcome = saved > 0 ? `redujo ${saved}%` : saved < 0 ? `aumentó ${Math.abs(saved)}%` : "dejó el tamaño igual";
      setNotice(`La copia local ${outcome}. El archivo original sigue intacto.`);
      setVideoStatus("");
      setMaxPrice("");
    } catch (error) {
      setVideoStatus("");
      setNotice(typeof error === "string" ? error : "No se pudo comprimir el video localmente.");
    } finally {
      setCompressing(false);
    }
  }

  async function processVideo() {
    if (!stagedVideo || !maxPrice || !permissions.current.platformAi || videoSubmittingRef.current) return;
    videoSubmittingRef.current = true;
    setVideoSubmitting(true);
    setVideoTimedOut(false);
    setVideoStatus("Preparando la carga…");
    setNotice("");
    setVideoPlan("");
    try {
      const job = await invoke<VideoJob>("start_video_job", {
        path: stagedVideo.path,
        maxPriceUsd: maxPrice,
        authorizePlatformAi: permissions.current.platformAi,
        authorizeVideoCharge: true,
      });
      // The five-minute job deadline begins when Platform AI has accepted the uploaded video.
      // Upload duration is a separate operation and must not consume the processing window.
      videoJobStartedAt.current = Date.now();
      setVideoJobId(job.jobId);
      setVideoPaused(false);
      setVideoStatus(`Video cargado. Platform AI está procesándolo (job ${job.jobId}).`);
      void followVideoJob(job.jobId, job.pollAfterSeconds);
    } catch (error) {
      setVideoStatus("");
      setNotice(typeof error === "string" ? error : "No se pudo iniciar el procesamiento del video.");
    } finally {
      videoSubmittingRef.current = false;
      setVideoSubmitting(false);
    }
  }

  async function followVideoJob(jobId: string, delaySeconds: number): Promise<void> {
    const startedAt = videoJobStartedAt.current;
    if (startedAt === null) return;
    const remainingMs = VIDEO_JOB_MAX_WAIT_MS - (Date.now() - startedAt);
    if (remainingMs <= 0 || videoJobTimedOut(startedAt, Date.now())) {
      setVideoPaused(true);
      setVideoTimedOut(true);
      setVideoStatus("Platform AI superó el límite local de 5 minutos. Detuve el seguimiento; la API no ofrece cancelar un job iniciado y podría seguir procesándolo hasta el límite de costo aceptado.");
      return;
    }
    await new Promise((resolve) => window.setTimeout(resolve, videoJobPollDelayMs(delaySeconds, remainingMs)));
    if (videoJobTimedOut(startedAt, Date.now())) {
      setVideoPaused(true);
      setVideoTimedOut(true);
      setVideoStatus("Platform AI superó el límite local de 5 minutos. Detuve el seguimiento; la API no ofrece cancelar un job iniciado y podría seguir procesándolo hasta el límite de costo aceptado.");
      return;
    }
    if (!permissions.current.platformAi) {
      setVideoPaused(true);
      setVideoStatus("Seguimiento detenido porque retiraste la autorización. El job puede seguir procesándose hasta el límite aceptado; reinicia Lumi para iniciar otra sesión.");
      return;
    }
    try {
      const result = await invoke<Record<string, unknown>>("poll_video_job", { jobId, authorizePlatformAi: permissions.current.platformAi });
      const state = String(result.state ?? "unknown");
      if (["done", "failed", "refused"].includes(state)) {
        setVideoJobId("");
        videoJobStartedAt.current = null;
        setVideoTimedOut(false);
        if (state !== "done") {
          setVideoOverlayOpen(true);
          setVideoStatus(`Platform AI terminó el job como “${state}”: ${videoJobFailureDetail(result)}`);
          return;
        }
        setVideoOverlayOpen(true);
        setVideoStatus("Extrayendo los pasos del video para que los revises…");
        const plan = await invoke<string>("make_video_plan", { jobId, authorizePlatformAi: permissions.current.platformAi });
        setVideoPlan(plan);
        setVideoStatus("Plan listo para revisar. No se ha ejecutado ningún paso.");
        return;
      }
      setVideoStatus(`Platform AI: ${state}${result.stage ? ` · ${String(result.stage)}` : ""}.`);
      void followVideoJob(jobId, Number(result.poll_after_seconds ?? 30));
    } catch (error) {
      setVideoStatus(typeof error === "string" ? error : "No se pudo consultar el job de video.");
    }
  }

  async function startVideoPlan() {
    if (!videoPlan || !permissions.current.platformAi) return;
    setVideoStatus("Iniciando el plan revisado…");
    try {
      const result = await invoke<string>("submit_mission", {
        objective: `Sigue este plan que revisé y elegí ejecutar. Usa estos pasos como objetivo, verifica cada resultado y detente si un paso requiere un dato, permiso o decisión que no está aquí.\n\n${videoPlan}`,
        allowMutations: permissions.current.mutations,
        authorizePlatformAi: permissions.current.platformAi,
      });
      setVideoStatus(result);
    } catch (error) {
      setVideoStatus(typeof error === "string" ? error : "No se pudo iniciar la misión.");
    }
  }

  return (
    <div
      className={`lumi-host${dragging ? " lumi-host--dragging" : ""}`}
    >
      <div
        className="lumi-host__titlebar"
        role="toolbar"
        aria-label="Mover ventana Lumi"
        title="Arrastra para mover Lumi"
        onMouseDown={(event) => {
          if (event.button === 0) void getCurrentWindow().startDragging();
        }}
      >
        <span>Lumi · Motus</span>
        <div className="lumi-host__window-actions">
          <span className="lumi-host__drag-hint" aria-hidden="true">⋮⋮</span>
          <button type="button" className="lumi-host__minimize" aria-label="Minimizar Lumi" title="Minimizar" onMouseDown={(event) => event.stopPropagation()} onClick={() => void getCurrentWindow().minimize()}>−</button>
        </div>
      </div>
      <main className="lumi-host__stage">
        <LumiPanel host={host} locale="pt-BR" context="Motus" />
        {videoOverlayOpen || dragging ? <div className="lumi-host__drop-mask" role="dialog" aria-modal="true" aria-label="Agregar video a la conversación">
          {stagedVideo ? <section className="lumi-host__video-card" aria-label="Procesar video">
            <header className="lumi-host__video-heading"><div><span className="lumi-host__video-kicker">LUMI · VIDEO</span><h2>Agregar a la conversación</h2></div><button type="button" className="lumi-host__close" aria-label="Cerrar" title={videoJobId ? "Ocultar; el proceso seguirá en curso" : "Cerrar"} onClick={() => setVideoOverlayOpen(false)}>×</button></header>
            <div className="lumi-host__file-row"><span className="lumi-host__file-icon" aria-hidden="true">▶</span><span className="lumi-host__file-name" title={stagedVideo.name}>{stagedVideo.name}</span><span>{(stagedVideo.sizeBytes / 1_048_576).toFixed(1)} MiB</span><button type="button" className="lumi-host__remove" disabled={Boolean(videoJobId)} onClick={() => { setStagedVideo(null); setEstimate(null); setMaxPrice(""); setVideoPlan(""); setVideoOverlayOpen(false); setVideoStatus(""); setNotice(""); }}>Quitar</button></div>
            <div className="lumi-host__video-scroll">
              {stagedVideo && !videoJobId && !videoPlan && <div className="lumi-host__video-controls">
                <div className="lumi-host__video-detection">
                  <span>Duración: <strong>{formatDuration(stagedVideo.durationSeconds)}</strong></span>
                  <span>Idioma hablado: <strong>se detectará automáticamente al procesar</strong></span>
                  <span>Video: <strong>{stagedVideo.media.videoTracks.length ? stagedVideo.media.videoTracks.map((track) => [track.width && track.height ? `${track.width} × ${track.height}` : "video", track.codec].filter(Boolean).join(" · ")).join("; ") : "sin pista de video detectada"}</strong></span>
                  <span>Audio: <strong>{stagedVideo.media.audioTracks.length ? stagedVideo.media.audioTracks.map((track) => [track.codec, track.language ? `etiqueta ${track.language}` : null, track.title].filter(Boolean).join(" · ")).join("; ") : "sin pista de audio detectada"}</strong></span>
                  <span>Subtítulos integrados: <strong>{stagedVideo.media.subtitleTrackCount ? `${stagedVideo.media.subtitleTrackCount} pista(s)` : "no detectados"}</strong></span>
                  {stagedVideo.media.title && <span>Título del archivo: <strong>{stagedVideo.media.title}</strong></span>}
                  {stagedVideo.media.creationTime && <span>Fecha de grabación: <strong>{stagedVideo.media.creationTime}</strong></span>}
                  {stagedVideo.media.container && <span>Formato: <strong>{stagedVideo.media.container.replaceAll(",", " · ")}</strong></span>}
                </div>
                {!stagedVideo.name.includes("-lumi-compressed-") && <div className="lumi-host__compression">
                  <button type="button" onClick={() => void compressSelectedVideo()} disabled={compressing}>Reducir tamaño localmente</button>
                  <span>Genera una copia H.264 1080p con FFmpeg, como Shutter Encoder. El original no se reemplaza ni se carga.</span>
                </div>}
                <button type="button" onClick={() => void estimateSelectedVideo()} disabled={!permissions.current.platformAi || compressing}>Estimar costo</button>
                {estimate && <div className="lumi-host__estimate"><strong>Estimación del job: USD {(estimate.total as { price_usd?: string } | undefined)?.price_usd ?? "—"}</strong><span>{((estimate.assumptions as string[] | undefined) ?? []).join(" ")}</span><span>La estimación histórica quedó por debajo del costo real observado. El límite protege el job; el almacenamiento temporal puede cobrarse por separado.</span><span>El contenido extraído también se enviará a Platform AI para preparar el plan revisable.</span><label>Límite máximo del job (USD)<input value={maxPrice} onChange={(event) => setMaxPrice(event.target.value)} placeholder="Ej. 5.00" /></label><button type="button" disabled={videoSubmitDisabled(videoSubmitting, Boolean(maxPrice), permissions.current.platformAi)} onClick={() => void processVideo()}>{videoSubmitting ? "Cargando video…" : "Autorizo la carga y el job con ese límite"}</button></div>}
              </div>}
              {videoStatus && <div className="lumi-host__video-status" role="status">{videoStatus}{videoPaused && !videoTimedOut && permissions.current.platformAi && videoJobId && <button type="button" onClick={() => { setVideoPaused(false); void followVideoJob(videoJobId, 1); }}>Reanudar seguimiento</button>}</div>}
              {videoPlan && <div className="lumi-host__plan"><h3>Pasos extraídos del video</h3><pre>{videoPlan}</pre><button type="button" disabled={!permissions.current.platformAi} onClick={() => void startVideoPlan()}>Revisé el plan: iniciar pasos</button></div>}
              {notice && <span className="lumi-host__notice" role="alert">{notice}</span>}
            </div>
          </section> : <section className="lumi-host__drop-prompt"><div className="lumi-host__drop-art" aria-hidden="true"><span>▶</span><span>✦</span><span>▤</span></div><h2>{videoStatus ? "Analizando tu video" : "Suelta tu video aquí"}</h2><p>{videoStatus || "Arrástralo aquí para añadirlo a la conversación"}</p>{notice && <span className="lumi-host__notice" role="alert">{notice}</span>}</section>}
        </div> : (videoJobId || stagedVideo || videoPlan) ? <button type="button" className="lumi-host__video-pill" onClick={() => setVideoOverlayOpen(true)}>{videoJobId ? "Video en proceso · Mostrar" : videoPlan ? "Plan del video · Mostrar" : "Video preparado · Mostrar"}</button> : null}
      </main>
      {platformAiAllowed || mutationsAllowed ? (
        <div className="lumi-host__session-state" role="status">
          {platformAiAllowed ? "Platform AI autorizada" : "Platform AI bloqueada"} · {mutationsAllowed ? "acciones habilitadas" : "acciones bloqueadas"}
        </div>
      ) : null}
    </div>
  );
}

createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <Chat />
  </React.StrictMode>,
);
