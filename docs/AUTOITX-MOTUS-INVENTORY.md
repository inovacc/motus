# Inventario AutoItX ↔ Motus
<!-- rev:002 (RFC 3339) 2026-12-02T13:43:16Z -->

Estado del worktree feat/lumi-learning, 2026-12-02. Este inventario separa lo integrado, las funciones exportadas y las capacidades que Motus ya resuelve.

## Evaluación

La opción más madura para Motus es una integración híbrida:

- Motus conserva la autoridad de la sesión de escritorio: serializa acciones, da prioridad a la persona, interrumpe ante entrada física, registra resultados y limita las herramientas.
- AutoItX sirve como adaptador de lectura para controles Win32 clásicos que UI Automation no expone bien. Hoy Motus lee texto de un control por HWND sin activar la ventana.
- Mouse, teclado, ventana, captura y portapapeles permanecen en Motus. Duplicar esas acciones con AutoItX omitiría la coordinación e historial de Motus.
- Procesos, ejecución con otra identidad, unidades de red y apagado quedan fuera del adaptador visual.

AutoIt 3.3.18.0 figura como la última versión estable oficial y fue publicada el 7 de septiembre de 2025. AutoItX es una interfaz COM/DLL que expone un subconjunto de AutoIt. Motus es más nuevo, pero más maduro en prioridad humana, límites y auditoría; AutoItX es más maduro en selectores y compatibilidad con controles clásicos. Fuentes: [descargas oficiales](https://www.autoitscript.com/site/autoit/downloads/), [historial](https://www.autoitscript.com/autoit3/docs/history.htm), [FAQ de AutoItX](https://www.autoitscript.com/wiki/FAQ), [identificadores de controles](https://www.autoitscript.com/autoit3/docs/intro/controls.htm).

## Componentes y ubicación

| Componente | AutoIt (paquete / API) | Motus (código del worktree) | Estado / decisión |
|---|---|---|---|
| Runtime de scripts | AutoIt3.exe; instalación `C:\Program Files (x86)\AutoIt3\` | Rust engine `src/engine.rs`, CLI `crates/cli/` | No se incorpora ejecución de scripts arbitrarios. |
| Compilador | Aut2Exe, incluido en la instalación de AutoIt | Cargo y `crates/cli/` | Ámbitos distintos; no se integra. |
| API externa | `AutoItX3.dll` / `AutoItX3_x64.dll`, COM y API `AU3_*` | `crates/desktop/win32/src/autoitx.rs`, `src/hand.rs`, `src/mcp.rs` | Motus expone solo lectura de texto por `Hand::control_text` y `windows_control_text`. |
| Distribución / procedencia | Oficial AutoIt 3.3.18.0; versiones y SHA-256 fijados en `third_party/autoitx/PROVENANCE.toml` | Descarga e instalación en `scripts/install-autoitx.ps1`; el DLL no se incluye en Git | El instalador valida hash y arquitectura; la integración vuelve a validar el DLL al cargarlo. |
| Headers e import libs | En el paquete SDK oficial de AutoItX; no vendorizados en el worktree | Tipos Win32 de `windows` crate; llamadas resueltas por `libloading` | No se compila ni redistribuye un binario AutoItX propio. |
| UDF / biblioteca de includes | Archivos `.au3` en `Include\` de la instalación | Funciones del engine en `src/` y `crates/` | Motus no carga ni ejecuta fuentes AutoIt. |
| Selectores clásicos | Sintaxis `CLASS`, `INSTANCE`, título/texto de AutoItX | `src/tools.rs::windows_control_text`; `win32::autoitx::control_text`; `win32::window` | AutoItX se usa para el control Win32 clásico; UIA permanece como lector distinto en `crates/desktop/win32/src/uia.rs`. |
| Mouse y teclado | `Mouse*` y `Send` en la DLL AutoItX | Coordinación `src/desktop.rs`, esquemas/router `src/tools.rs`, entrada nativa `crates/desktop/win32/src/input.rs` | Motus conserva la ruta de mutación para pasar por turnos, parada humana y auditoría. |
| Ventanas | Familia `Win*` de AutoItX | Lógica `src/window_act.rs`; backend `crates/desktop/win32/src/window.rs`; lista en `src/tools.rs` | Las acciones existentes de Motus hacen lectura de vuelta y aplican controles de integridad. |
| Portapapeles | `ClipGet`, `ClipPut` | `src/clipboard.rs`, `src/desktop/clipboard.rs`, `crates/desktop/win32/src/clipboard.rs` | Motus añade historial, límites y coordinación; el puente AutoItX no duplica la API. |
| Observabilidad | Au3Info y ayuda incluida con AutoIt | `src/journal.rs`, `src/tools.rs` (`actions_status`, `actions_history`), `src/mcp.rs` | Motus registra las operaciones de su propio motor. |
| Autoría y documentación | SciTE4AutoIt3, CHM y ejemplos del instalador oficial | `README.md`, `docs/` | Herramientas de autoría no se incluyen en Motus. |

Motus también contiene `crates/desktop/win32/src/{activity,border,capture,clipboard,dpapi,input,pipe,session,system,tray,uia,window}.rs`; y en `src/`, `app.rs`, `caller.rs`, `callers.rs`, `clipboard.rs`, `code.rs`, `config.rs`, `control.rs`, `coordination.rs`, `desktop.rs`, `desktop/{capture,clipboard,watch}.rs`, `engine.rs`, `extension.rs`, `hand.rs`, `image.rs`, `journal.rs`, `keyboard.rs`, `keys.rs`, `limit.rs`, `mcp.rs`, `motion.rs`, `presence.rs`, `recording.rs`, `rng.rs`, `server.rs`, `steps.rs`, `stopfile.rs`, `testing.rs`, `text_file.rs`, `tools.rs`, `typing.rs`, `verify.rs`, `wait.rs`, `window_act.rs`. Los nombres de módulos Rust se corresponden con las rutas listadas; `crates/desktop/win32/src/lib.rs` declara la frontera Windows y las exportaciones.

## API exportada por AutoItX

Inventario de las 117 funciones AU3_* declaradas en AutoItX3_DLL.h de 3.3.18.0. AU3_INTDEFAULT es una macro, no una función.

| Familia | Funciones | Relación con Motus |
|---|---|---|
| Runtime y opciones (7) | AutoItSetOption, error, Init, IsAdmin, Opt, Sleep, Shutdown | Inicialización y errores se usan internamente; configuración global, sleep y apagado no se exponen. |
| Portapapeles (2) | ClipGet, ClipPut | Motus ya ofrece lectura, copia, historial y pegado con control de datos. |
| Controles (32) | ControlClick, ControlClickByHandle, ControlCommand, ControlCommandByHandle, ControlDisable, ControlDisableByHandle, ControlEnable, ControlEnableByHandle, ControlFocus, ControlFocusByHandle, ControlGetFocus, ControlGetFocusByHandle, ControlGetHandle, ControlGetHandleAsText, ControlGetPos, ControlGetPosByHandle, ControlGetText, ControlGetTextByHandle, ControlHide, ControlHideByHandle, ControlListView, ControlListViewByHandle, ControlMove, ControlMoveByHandle, ControlSend, ControlSendByHandle, ControlSetText, ControlSetTextByHandle, ControlShow, ControlShowByHandle, ControlTreeView, ControlTreeViewByHandle | Integrada: ControlGetHandle + ControlGetTextByHandle bajo windows_control_text. Otras mutaciones requieren pasar por el coordinador Motus. |
| Mapeo de unidades (3) | DriveMapAdd, DriveMapDel, DriveMapGet | Fuera del control visual; no se expone. |
| Mouse (8) | MouseClick, MouseClickDrag, MouseDown, MouseGetCursor, MouseGetPos, MouseMove, MouseUp, MouseWheel | Motus ya ofrece movimiento, click, doble click, scroll y drag con parada por actividad humana. |
| Píxeles (3) | PixelChecksum, PixelGetColor, PixelSearch | Motus captura pantalla; no se añade una API paralela sin necesidad concreta. |
| Procesos (5) | ProcessClose, ProcessExists, ProcessSetPriority, ProcessWait, ProcessWaitClose | No se exponen: no son automatización de controles de escritorio. |
| Lanzamiento de procesos (4) | Run, RunAs, RunAsWait, RunWait | No se exponen; ejecutar con otra identidad eludiría la frontera Motus. |
| Teclado (1) | Send | Motus ya tipa combinaciones y secuencias y protege su ejecución. |
| Barra de estado (2) | StatusbarGetText, StatusbarGetTextByHandle | Candidato futuro de lectura clásica; todavía no está integrado. |
| Tooltip (1) | ToolTip | No requerido para leer o accionar una app objetivo. |
| Ventanas (49) | WinActivate, WinActivateByHandle, WinActive, WinActiveByHandle, WinClose, WinCloseByHandle, WinExists, WinExistsByHandle, WinGetCaretPos, WinGetClassList, WinGetClassListByHandle, WinGetClientSize, WinGetClientSizeByHandle, WinGetHandle, WinGetHandleAsText, WinGetPos, WinGetPosByHandle, WinGetProcess, WinGetProcessByHandle, WinGetState, WinGetStateByHandle, WinGetText, WinGetTextByHandle, WinGetTitle, WinGetTitleByHandle, WinKill, WinKillByHandle, WinMenuSelectItem, WinMenuSelectItemByHandle, WinMinimizeAll, WinMinimizeAllUndo, WinMove, WinMoveByHandle, WinSetOnTop, WinSetOnTopByHandle, WinSetState, WinSetStateByHandle, WinSetTitle, WinSetTitleByHandle, WinSetTrans, WinSetTransByHandle, WinWait, WinWaitActive, WinWaitActiveByHandle, WinWaitByHandle, WinWaitClose, WinWaitCloseByHandle, WinWaitNotActive, WinWaitNotActiveByHandle | Motus ya ofrece la superficie necesaria con lectura de vuelta y resultados explícitos; no se duplica. |

## Acciones MCP actuales de Motus

Las 30 herramientas se registran en src/tools.rs; src/mcp.rs implementa el transporte.

| Área | Herramientas |
|---|---|
| Estado y lectura | status, windows_list, windows_control_text, screen_capture, wait, wait_change |
| Puntero | mouse_move, mouse_click, mouse_double_click, mouse_scroll, mouse_drag |
| Teclado | keyboard_type_text, keyboard_type_file, keyboard_press_keys, keyboard_hold_keys |
| Ventanas | windows_activate, windows_minimize, windows_set_state, windows_move, windows_close, windows_set_topmost |
| Coordinación y auditoría | actions_status, actions_history, desktop_acquire, desktop_release, desktop_queue |
| Portapapeles | clipboard_read, clipboard_copy, clipboard_history, clipboard_paste |

## Pruebas y cobertura

- Suite del workspace en el host: 560 pasadas, 0 fallidas y 1 ignorada (test vivo de AutoItX), ejecutada después de los cambios.
- Test vivo en Windows del host: AutoItX x64 con hash fijado leyó el texto esperado de un control Edit oculto creado como fixture; no envió entrada a la sesión personal.
- linked clone Windows 10 Pro 22H2, build 19045.3803: `cargo test --locked --offline -j2` terminó con código 0; los doc-tests también pasaron. Se filtraron siete pruebas dependientes del escritorio interactivo o del checkout Git, que no está instalado en la VM: el test del servidor stdio, cuatro pruebas del portapapeles (el servicio corre en sesión 0), `one_name_is_in_no_tracked_file` y `the_session_lock_flag_can_be_read` (WTSSessionInfoEx no está disponible en sesión 0). El test de AutoItX excluido del test general se ejecutó aparte.
- Test vivo de AutoItX en la VM: `reads_text_from_a_classic_edit_control_with_autoitx` pasó (1/1) usando la DLL x64 verificada y un control Edit Win32 creado por el test. Resultado del runner: `run_end ok=true`, 11 pasos correctos, 0 fallidos.
- Cobertura de acciones: el test de registro comprueba que el router MCP y la tabla contienen los mismos 30 nombres (`src/tools.rs::the_table_and_the_router_name_exactly_the_same_tools`), pero eso no ejecuta las 30 acciones. Hay pruebas unitarias de lógica para las seis acciones de ventana en `src/window_act.rs`, normalización de entrada para el backend de mouse en `crates/desktop/win32/src/input.rs`, y políticas/canales/esquemas en `src/tools.rs`; esos tests no equivalen a pruebas vivas de movimiento del puntero, teclado, portapapeles o cambios de ventana en Windows.
- El trayecto `Hand → AutoItX` y el trayecto `dispatch de windows_control_text → AutoItX` tienen tests vivos preparados en `src/hand.rs` y `src/tools.rs`, pero el intento actual aún no arrancó el agente de la VM; no se les atribuye un resultado hasta que `events-28.log` lo registre.
- La lectura real de AutoItX requiere DLL x64 verificada y un control Win32 de fixture. Las pruebas automatizadas deben evitar la sesión personal del operador.

## Madurez comparada por capacidad

| Capacidad | Más madura hoy | Evidencia / límite |
|---|---|---|
| Selectores de control Win32 clásico y lectura por HWND | AutoItX | `ControlGetHandle` + `ControlGetTextByHandle` pasan en prueba viva de VM; Motus integra solo esta lectura. |
| Controles modernos con patrones de accesibilidad | Motus/UIA | `crates/desktop/win32/src/uia.rs`; el lector clásico de AutoItX no sustituye UI Automation. |
| Automatización de escritorio con prioridad humana, turnos y emergencia | Motus | Coordinador y guardas en `src/desktop.rs`; no es una capacidad ofrecida por AutoItX. |
| Acciones de mouse, teclado y ventanas con política e historial | Motus | Las acciones están en el router y engine propios; la cobertura viva individual en la VM aún es incompleta. |
| Superficie clásica de automatización de scripts y controles | AutoIt | AutoIt incluye runtime, UDF y muchas más llamadas; Motus no ofrece paridad de las 117 exportaciones AutoItX. |
| Auditoría de herramientas MCP, permisos por peer y coordinación local | Motus | `src/mcp.rs`, `src/tools.rs`, `crates/link/src/grants.rs`; fuera del alcance de AutoItX. |

## Separación de dominios (2026-12-02, árbol de trabajo, sin commit)

Regla: Motus es lo único que cambia el escritorio, y lo hace dentro de `Desktop::run` (turno, prioridad de la
persona, parada de emergencia, imagen antes y después, registro). AutoItX lee libremente; cambia algo solo como
acción de Motus. El detalle está en [designs/window-map-and-control-actions.md](designs/window-map-and-control-actions.md).

| Dominio | Quién | Herramienta MCP |
|---|---|---|
| Leer controles clásicos (clase, id, estado, texto, posición), datos de la ventana, filas de ListView, nodos de TreeView | AutoItX, solo lectura | `windows_inspect`, `windows_control_text` |
| Leer elementos sin ventana propia (aplicaciones modernas, navegadores, ítems de lista) | UI Automation, solo lectura | `windows_inspect` (`elements`, `reader: "uia"`) |
| Pulsar, marcar, escribir y seleccionar en un control clásico sin puntero | AutoItX dentro de una acción de Motus | `windows_control_act` |
| Minimizar, maximizar, restaurar, cerrar, mover, activar | Motus (Win32 directo) | `windows_minimize`, `windows_set_state`, `windows_close`, `windows_move`, `windows_activate` |
| Puntero, teclado, portapapeles, captura, esperas | Motus | `mouse_*`, `keyboard_*`, `clipboard_*`, `screen_capture`, `wait*` |
| Turnos entre agentes, prioridad humana, emergencia, evidencia, historial | Motus | `desktop_*`, `actions_*`, `status` |

Solapamientos, y cuál se usa:

- **Clic en un botón:** `mouse_click` (puntero) y `windows_control_act press` (sin puntero). El segundo cuando el mapa
  da el control; el primero para lo que no tiene control direccionable.
- **Escribir texto:** `keyboard_type_text` (teclas, en lo que tenga el foco) y `windows_control_act set_text`
  (reemplaza el texto de un campo clásico, sin foco).
- **Leer un campo:** UI Automation para el control con foco tras teclear; AutoItX para cualquier control clásico por
  selector.
- **Ventanas:** AutoItX tiene `WinClose`, `WinSetState`, `WinMove`; no se usan, Motus ya lo hace con lectura posterior.

Funciones de AutoItX en uso (13 de 117): `AU3_Init`, `AU3_error`, `AU3_WinGetClassListByHandle`,
`AU3_ControlGetHandle`, `AU3_ControlGetPosByHandle`, `AU3_ControlGetTextByHandle`, `AU3_ControlGetFocusByHandle`,
`AU3_StatusbarGetTextByHandle`, `AU3_ControlListViewByHandle`, `AU3_ControlTreeViewByHandle` (lectura);
`AU3_ControlClickByHandle`, `AU3_ControlCommandByHandle`, `AU3_ControlSetTextByHandle` (solo desde
`windows_control_act`).

Códigos de resultado propios de esta frontera, además de los generales de Motus: `window_gone`,
`window_not_responding`, `elevated_window`, `control_not_found`, `control_unreadable`, `invalid` (selector o petición mal formados), los seis
`autoitx_*`, y para actuar `control_hidden`, `control_disabled`, `action_not_available`, `option_not_found`,
`control_act_failed`, `control_state_not_reached`.

No traído de AutoItX: envío de teclas y ratón (`Send`, `MouseClick`, `ControlSend`), procesos (`Run`, `ProcessClose`),
píxeles (`PixelSearch`), mover/ocultar/habilitar controles, y seleccionar filas de ListView o nodos de TreeView.
