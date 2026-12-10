const { invoke } = window.__TAURI__.core;
document.querySelector("#restore").addEventListener("click", () => invoke("restore_chat_command"));
