(function () {
  "use strict";

  var MAX_MESSAGE_BYTES = 32 * 1024;
  var MAX_MESSAGES_PER_SECOND = 10;
  var CONTAINER_ID = "xylitol-thing-overlay";

  var current = null;

  function textBytes(value) {
    var text = typeof value === "string" ? value : JSON.stringify(value);
    if (typeof text !== "string") text = String(text);
    if (typeof TextEncoder !== "undefined") {
      return new TextEncoder().encode(text).length;
    }
    return text.length;
  }

  function container() {
    var el = document.getElementById(CONTAINER_ID);
    if (!el) {
      el = document.createElement("div");
      el.id = CONTAINER_ID;
      el.hidden = true;
      document.body.appendChild(el);
    }
    return el;
  }

  function clearSurface() {
    if (!current) return;
    var session = current;
    current = null;
    try {
      if (session.port) session.port.close();
    } catch (_) {}
    if (session.iframe && session.iframe.parentNode) {
      session.iframe.parentNode.removeChild(session.iframe);
    }
    var host = container();
    host.hidden = true;
    while (host.firstChild) host.removeChild(host.firstChild);
    if (typeof session.onClose === "function") {
      try {
        session.onClose();
      } catch (_) {}
    }
    var app = document.getElementById("app");
    if (app && typeof app.focus === "function") app.focus();
  }

  function sendState(session) {
    if (!session.port) return;
    session.port.postMessage({
      type: "host.state",
      surfaceId: session.surfaceId,
      role: session.role,
      revision: (session.state && session.state.revision) || 0,
      state: session.state,
      stateText: (session.state && session.state.state_text) || "",
    });
  }

  function firstPresent(values) {
    for (var i = 0; i < values.length; i++) {
      if (values[i] !== undefined && values[i] !== null) return values[i];
    }
    return null;
  }

  function normalizePatch(data) {
    var candidate = data.patch;
    if (
      candidate &&
      typeof candidate === "object" &&
      (candidate.type === "toggle_checklist" ||
        candidate.type === "set_select" ||
        candidate.type === "set_input" ||
        candidate.type === "raw")
    ) {
      return candidate;
    }
    var source = candidate && typeof candidate === "object" ? candidate : {};
    var dataPatch = firstPresent([
      data.data_patch,
      data.dataPatch,
      source.data_patch,
      source,
    ]);
    var stateText = firstPresent([
      data.state_text,
      data.stateText,
      source.state_text,
    ]);
    return {
      type: "raw",
      data_patch: dataPatch === null ? {} : dataPatch,
      state_text: stateText,
    };
  }

  function handleMessage(session, data) {
    if (!data || typeof data !== "object") return;
    if (textBytes(data) > MAX_MESSAGE_BYTES) return;
    var now = Date.now();
    if (now - session.windowStart >= 1000) {
      session.windowStart = now;
      session.windowCount = 0;
    }
    session.windowCount += 1;
    if (session.windowCount > MAX_MESSAGES_PER_SECOND) return;
    if (data.type === "thing.ready") {
      sendState(session);
      return;
    }
    if (data.type === "thing.close") {
      close();
      return;
    }
    if (session.role === "viewer") return;
    if (data.type === "thing.patch") {
      if (typeof session.onPatch === "function") {
        session.onPatch(normalizePatch(data));
      }
      return;
    }
    if (data.type === "thing.action") {
      var actionId =
        data.actionId || (data.action && data.action.id) || "";
      if (!actionId) return;
      var prompt = data.prompt || (data.action && data.action.prompt) || "";
      if (typeof session.onAction === "function") {
        session.onAction(actionId, prompt);
      }
      return;
    }
  }

  function open(options) {
    if (!options || !options.frameUrl) return;
    if (current) {
      var previous = current;
      current = null;
      try {
        if (previous.port) previous.port.close();
      } catch (_) {}
      if (previous.iframe && previous.iframe.parentNode) {
        previous.iframe.parentNode.removeChild(previous.iframe);
      }
      if (typeof previous.onClose === "function") {
        try {
          previous.onClose();
        } catch (_) {}
      }
    }
    var host = container();
    host.hidden = false;
    while (host.firstChild) host.removeChild(host.firstChild);

    var iframe = document.createElement("iframe");
    iframe.setAttribute("sandbox", "allow-scripts");
    iframe.setAttribute("title", options.title || "xylitol surface");
    iframe.style.position = "fixed";
    iframe.style.inset = "0";
    iframe.style.width = "100%";
    iframe.style.height = "100%";
    iframe.style.border = "0";
    iframe.style.background = "#ffffff";
    iframe.style.zIndex = "2147483647";
    iframe.tabIndex = 0;

    var closeButton = document.createElement("button");
    closeButton.type = "button";
    closeButton.textContent = "关闭";
    closeButton.style.position = "fixed";
    closeButton.style.top = "8px";
    closeButton.style.right = "8px";
    closeButton.style.zIndex = "2147483648";
    closeButton.addEventListener("click", function () {
      close();
    });

    var session = {
      surfaceId: options.surfaceId || "",
      role: options.role || "viewer",
      state: options.state || {},
      onPatch: options.onPatch,
      onAction: options.onAction,
      onClose: options.onClose,
      iframe: iframe,
      port: null,
      windowStart: 0,
      windowCount: 0,
    };
    current = session;
    iframe.addEventListener("load", function () {
      if (current !== session) return;
      var channel = new MessageChannel();
      session.port = channel.port1;
      channel.port1.onmessage = function (event) {
        if (current !== session) return;
        handleMessage(session, event.data);
      };
      if (iframe.contentWindow) {
        iframe.contentWindow.postMessage(
          { type: "xylitol.bridge.init" },
          "*",
          [channel.port2],
        );
      }
      sendState(session);
      try {
        iframe.focus();
      } catch (_) {}
    });
    iframe.src = options.frameUrl;
    host.appendChild(closeButton);
    host.appendChild(iframe);
  }

  function update(options) {
    if (!current || !options) return;
    if (options.surfaceId && options.surfaceId !== current.surfaceId) return;
    if (options.state) current.state = options.state;
    if (options.role) current.role = options.role;
    sendState(current);
  }

  function close(surfaceId) {
    if (!current) return;
    if (surfaceId && surfaceId !== current.surfaceId) return;
    clearSurface();
  }

  window.__xylitolOverlay = { open: open, update: update, close: close };
})();
