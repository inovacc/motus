const { invoke } = window.__TAURI__.core;
const objective = document.querySelector("#objective");
const send = document.querySelector("#send");
const messages = document.querySelector("#messages");
const notice = document.querySelector("#notice");
const allowMutations = document.querySelector("#allow-mutations");
const allowPlatform = document.querySelector("#allow-platform");

function addMessage(kind, text) {
  const item = document.createElement("div");
  item.className = `message ${kind}`;
  item.textContent = text;
  messages.append(item);
  item.scrollIntoView({ block: "nearest" });
}

async function submit() {
  const text = objective.value.trim();
  if (!text || send.disabled) return;
  if (!allowPlatform.checked) {
    notice.textContent = "Activa la autorización de Platform AI para enviar esta misión. No se ha enviado nada.";
    allowPlatform.focus();
    return;
  }
  addMessage("user", text);
  objective.value = "";
  send.disabled = true;
  notice.textContent = "Enviando la misión a Motus…";
  try {
    const result = await invoke("submit_mission", {
      objective: text,
      allowMutations: allowMutations.checked,
      authorizePlatformAi: allowPlatform.checked,
    });
    addMessage("lumi", result);
    notice.textContent = "Motus recibió una respuesta. Revisa el resultado antes de continuar.";
  } catch (error) {
    addMessage("lumi", `No se pudo enviar la misión: ${error}`);
    notice.textContent = "No se ha demostrado una ejecución de la misión.";
  } finally {
    send.disabled = false;
    objective.focus();
  }
}

send.addEventListener("click", submit);
objective.addEventListener("keydown", event => {
  if (event.key === "Enter" && !event.shiftKey) {
    event.preventDefault();
    submit();
  }
});
document.querySelector("#close").addEventListener("click", () => invoke("hide_chat"));
window.__TAURI__.event.listen("mission-finished", event => {
  addMessage("lumi", event.payload);
  notice.textContent = "La ejecución terminó o quedó en pausa. Revisa el resultado de Motus.";
});

const Recognition = window.SpeechRecognition || window.webkitSpeechRecognition;
const voiceButton = document.querySelector("#voice");
const voiceLabel = document.querySelector("#voice-label");
if (!Recognition || !("processLocally" in Recognition.prototype)) {
  voiceButton.disabled = true;
  voiceLabel.textContent = "Voz no disponible";
} else {
  voiceButton.addEventListener("click", async () => {
    try {
      const availability = await Recognition.available({ langs: ["es-ES"], processLocally: true });
      if (availability !== "available") {
        voiceLabel.textContent = "Instala el paquete de voz local";
        return;
      }
      const recognition = new Recognition();
      recognition.lang = "es-ES";
      recognition.processLocally = true;
      recognition.continuous = false;
      recognition.interimResults = false;
      voiceLabel.textContent = "Escuchando…";
      recognition.onresult = event => {
        objective.value = `${objective.value} ${event.results[0][0].transcript}`.trim();
        voiceLabel.textContent = "Voz local";
        objective.focus();
      };
      recognition.onerror = () => { voiceLabel.textContent = "Voz local"; };
      recognition.onend = () => { voiceLabel.textContent = "Voz local"; };
      recognition.start();
    } catch {
      voiceLabel.textContent = "Voz local no disponible";
    }
  });
}
