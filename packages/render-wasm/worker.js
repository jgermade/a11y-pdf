// The module worker behind `createWorkerRenderer`: one renderer, renders in order.
import { createRenderer } from "./index.js";

let renderer = null;
let init = null;

self.addEventListener("message", async (e) => {
  if (e.data.init) {
    init = e.data.init;
    return;
  }
  const { id, html, options } = e.data;
  try {
    renderer ??= createRenderer({
      module: init?.module,
      fonts: init?.fonts,
    });
    const { pdf, report } = await (await renderer).render(html, options);
    self.postMessage({ id, pdf, report }, [pdf.buffer]);
  } catch (error) {
    // (After a trap the renderer makes a new instance itself at the next render.)
    self.postMessage({ id, error: String(error?.message ?? error) });
  }
});
