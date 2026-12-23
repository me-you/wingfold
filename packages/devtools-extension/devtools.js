// The extension's entry in the browser's developer tools: a "Wingfold" panel, and a
// "Wingfold" pane in the Elements panel's sidebar (the component of the selected element).
// Both read the page's `window.__wf_devtools` (pages of `wingfold kit dev` and of `wingfold build --dev` have it).

chrome.devtools.panels.create("Wingfold", "icons/icon-32.png", "panel.html");

chrome.devtools.panels.elements.createSidebarPane("Wingfold", (pane) => {
  const update = () =>
    pane.setExpression(
      "window.__wf_devtools ? (__wf_devtools.at($0) ?? { 'component': 'this element is not inside a component' }) : { 'wf': 'no Wingfold debugging information on this page (wingfold kit dev or wingfold build --dev)' }",
      "Wingfold component",
    );
  update();
  chrome.devtools.panels.elements.onSelectionChanged.addListener(update);
});
