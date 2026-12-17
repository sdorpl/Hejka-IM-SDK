// Wtyczka „Makra” dla Hejka IM (wzór na podstawie aqq-makra).
// 1. Przyciski w grupie „Makra” na pasku okna rozmowy wstawiają wybrane makro.
// 2. Wpisanie /m1, /m2 lub /m3 w wysyłanej wiadomości automatycznie rozwija makro.

function macroText(id) {
  const val = hejka.settings[id];
  return typeof val === "string" ? val : "";
}

hejka.on("command", async (c) => {
  if (c.command !== "m1" && c.command !== "m2" && c.command !== "m3") return;
  const text = macroText(c.command);
  if (!text) {
    await hejka.notify("To makro jest puste. Ustaw je w opcjach wtyczki.", "Makra");
    return;
  }
  const account = String(c.account || "").split("/")[0];
  const jid = String(c.jid || "").split("/")[0];
  await hejka.insertText(account, jid, text);
});

hejka.filter("send", (msg) => {
  const trimmed = (msg.text || "").trim();
  if (trimmed === "/m1" || trimmed === "/m2" || trimmed === "/m3") {
    const text = macroText(trimmed.slice(1));
    if (text) {
      return { text };
    }
  }
  return {};
});
