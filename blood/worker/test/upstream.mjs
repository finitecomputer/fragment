// What the test Worker asks over `fetch`.
export default {
  async fetch(request) {
    const { pathname } = new URL(request.url);
    if (pathname === "/shout") {
      const text = await request.text();
      return new Response(text.toUpperCase(), { status: 201, headers: { "content-type": "text/shout", "x-saw": `${request.method} ${request.headers.get("x-from")}` } });
    }
    if (pathname === "/slow") {
      await new Promise((resolve) => setTimeout(resolve, 10_000));
      return new Response("late");
    }
    if (pathname === "/ws") {
      const { 0: client, 1: server } = new WebSocketPair();
      server.accept();
      server.addEventListener("message", ({ data }) => {
        if (data === "bye") return server.close(4002, "done");
        server.send(`heard ${data}`);
        server.send(new Uint8Array(5));
      });
      return new Response(null, { status: 101, webSocket: client });
    }
    return new Response("nothing here", { status: 404 });
  },
};
