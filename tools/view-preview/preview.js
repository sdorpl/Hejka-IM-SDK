// Strona podglądu: dwie ramki z oknem widoku (frame.html) i dziennik zdarzeń, które dostałaby wtyczka.
"use strict";
const q = new URLSearchParams(location.search);
const file = q.get("file") || "view.json";
const extra = q.get("phone") ? `&${q.get("phone")}` : "";
document.getElementById("file").textContent = `Plik: ${file}`;
document.getElementById("desk").src = `frame.html?file=${encodeURIComponent(file)}`;
document.getElementById("phone").src = `frame.html?mode=phone&file=${encodeURIComponent(file)}${extra}`;
const log = document.getElementById("log");
let first = true;
addEventListener("message", (e) => {
  const m = e.data || {};
  if (m.type !== "event" && m.type !== "error") return;
  if (first) { log.textContent = ""; first = false; }
  const li = document.createElement("li");
  const code = document.createElement("code");
  code.textContent = m.type === "error" ? `błąd: ${m.text}` : `[${m.frame}] ${m.name} ${JSON.stringify(m.data)}`;
  li.append(code);
  log.prepend(li);
});
