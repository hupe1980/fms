// Screenshots open full size: each image in a guide becomes a link to its file (so a new
// tab or a plain click without this script still works), and a click opens it in a dialog
// that fits the screen. Clicking the image toggles 1:1; Escape, the close button or a click
// outside it closes the dialog.
(() => {
  const images = document.querySelectorAll(".prose img");
  if (!images.length) return;

  const dialog = document.createElement("dialog");
  dialog.className = "zoom";
  dialog.innerHTML =
    '<figure><img alt=""><figcaption></figcaption></figure>' +
    '<button type="button" class="zoom-close" aria-label="Close">×</button>';
  document.body.append(dialog);
  const big = dialog.querySelector("img");
  const caption = dialog.querySelector("figcaption");

  const open = (img) => {
    big.src = img.currentSrc || img.src;
    big.alt = img.alt;
    caption.textContent = img.alt;
    dialog.classList.remove("actual");
    dialog.showModal();
  };

  big.addEventListener("click", () => dialog.classList.toggle("actual"));
  dialog.querySelector(".zoom-close").addEventListener("click", () => dialog.close());
  dialog.addEventListener("click", (e) => {
    if (e.target === dialog) dialog.close();
  });

  for (const img of images) {
    if (img.closest("a")) continue;
    const link = document.createElement("a");
    link.href = img.currentSrc || img.src;
    link.className = "zoom-in";
    link.title = "Open full size";
    img.replaceWith(link);
    link.append(img);
    link.addEventListener("click", (e) => {
      if (e.metaKey || e.ctrlKey || e.shiftKey || e.button !== 0) return;
      e.preventDefault();
      open(img);
    });
  }
})();
