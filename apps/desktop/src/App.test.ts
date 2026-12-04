import { expect, test } from "vitest";
import { createApp } from "vue";
import App from "./App.vue";

test("shows the product name", () => {
  const root = document.createElement("div");
  document.body.append(root);
  const app = createApp(App);
  try {
    app.mount(root);
    expect(document.querySelector("h1")?.textContent).toBe("signxline");
  } finally {
    app.unmount();
    root.remove();
  }
  expect(document.querySelector("h1")).toBeNull();
});
