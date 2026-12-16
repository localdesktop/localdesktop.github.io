// The app shows the manual in a frame while it sets up: there, the Download button has no use.
if (typeof window !== "undefined" && window.self !== window.top) {
  document.documentElement.dataset.embedded = "";
}
