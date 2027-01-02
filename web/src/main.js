// The browser owns session cookies, navigation and downloads. Rune owns the UI.
const boot = document.getElementById("boot");
try {
  const ui = await import(/* @vite-ignore */ "/rune/sietch_ui.js");
  await ui.default();

  window.sendRequest = async (body) => {
    let reply;
    try {
      const response = await fetch("/api/request", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body,
      });
      reply =
        response.status === 401
          ? JSON.stringify({
              error: {
                message: "Sign in from this computer. Run sietch ui to open a new sign-in link.",
              },
            })
          : await response.text();
    } catch {
      reply = JSON.stringify({ error: { message: "Can't reach the sietch daemon on this computer." } });
    }
    ui.reply(reply);
  };
  window.route = (path) => {
    if (location.pathname !== "/" + path) history.pushState(null, "", "/" + path);
  };
  window.download = (json) => {
    const link = document.createElement("a");
    link.href = "/api/download?" + new URLSearchParams(JSON.parse(json));
    link.download = "";
    link.click();
  };
  window.theme = (dark) => localStorage.setItem("sietch-theme", dark ? "dark" : "light");
  window.addEventListener("popstate", () => ui.navigate(location.pathname));
  const theme = localStorage.getItem("sietch-theme");
  ui.start(
    location.pathname,
    theme ? theme === "dark" : matchMedia("(prefers-color-scheme: dark)").matches,
  );
  boot.remove();

  let timer;
  function refresh() {
    if (!timer)
      timer = setTimeout(() => {
        timer = null;
        if (!document.hidden) ui.live();
      }, 250);
  }
  let delay = 500;
  function connect() {
    const url = new URL("/api/events", location.href);
    url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
    const socket = new WebSocket(url);
    socket.onopen = () => {
      delay = 500;
      refresh();
    };
    socket.onmessage = refresh;
    socket.onclose = () => {
      setTimeout(connect, delay);
      delay = Math.min(delay * 2, 30000);
    };
  }
  connect();
  setInterval(refresh, 30000);
  document.addEventListener("visibilitychange", refresh);
} catch (error) {
  boot.textContent = "Could not start sietch. Reload the page or check the installed web assets.";
  console.error(error);
}
