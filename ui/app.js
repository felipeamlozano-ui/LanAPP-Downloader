(() => {
  const MAX_RENDERED_ITEMS = 120;
  const i18n = window.LanI18n || {
    t: (k) => k,
    apply: () => {},
    setLang: (l) => l,
    getLang: () => "pt-BR",
    isMac: (() => {
      const p = (navigator.platform || "").toLowerCase();
      const ua = (navigator.userAgent || "").toLowerCase();
      return p.includes("mac") || ua.includes("macintosh") || ua.includes("mac os x");
    })(),
    modKey: (() => {
      const p = (navigator.platform || "").toLowerCase();
      const ua = (navigator.userAgent || "").toLowerCase();
      return p.includes("mac") || ua.includes("macintosh") || ua.includes("mac os x") ? "⌘" : "Ctrl";
    })(),
  };
  const IS_MAC = Boolean(i18n.isMac);

  const state = {
    tab: "url",
    formato: "MP3",
    plMode: "0",
    dlFilter: "all",
    cfg: null,
    queuePaused: false,
    items: new Map(),
  };

  const cardNodes = new Map();
  let initialized = false;

  const lastHeader = {
    badge: "",
    title: "",
    sub: "",
    empty: "",
    capText: "",
  };

  const els = {
    navIndicator: document.getElementById("navIndicator"),
    tabs: Array.from(document.querySelectorAll(".seg-tab")),
    views: {
      url: document.getElementById("view-url"),
      downloads: document.getElementById("view-downloads"),
      explore: document.getElementById("view-explore"),
      config: document.getElementById("view-config"),
    },
    exploreTabs: document.getElementById("exploreTabs"),
    exploreOmnibox: document.getElementById("exploreOmnibox"),
    exploreDest: document.getElementById("exploreDest"),
    exploreViewport: document.getElementById("exploreViewport"),
    btnExpPlaylist: document.getElementById("btnExpPlaylist"),
    cookieSessions: document.getElementById("cookieSessions"),
    dlBadge: document.getElementById("dlBadge"),
    dlList: document.getElementById("dlList"),
    dlEmpty: document.getElementById("dlEmpty"),
    dlSummaryTitle: document.getElementById("dlSummaryTitle"),
    dlSummarySub: document.getElementById("dlSummarySub"),
    btnToggleQueue: document.getElementById("btnToggleQueue"),
    btnRetryAll: document.getElementById("btnRetryAll"),
    clientName: document.getElementById("clientName"),
    clientsList: document.getElementById("clientsList"),
    linksBox: document.getElementById("linksBox"),
    clipStatusText: document.getElementById("clipStatusText"),
    cfgQuickDir: document.getElementById("cfgQuickDir"),
    cfgTray: document.getElementById("cfgTray"),
    cfgFallbackAudio: document.getElementById("cfgFallbackAudio"),
    cfgAgyModel: document.getElementById("cfgAgyModel"),
    diagGrid: document.getElementById("diagGrid"),
    toast: document.getElementById("toast"),
  };

  const capNote = document.createElement("div");
  capNote.className = "dl-cap-note";
  capNote.style.display = "none";
  els.dlList.appendChild(capNote);

  const ICONS = {
    top: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M12 19V5"/><path d="m5 12 7-7 7 7"/><path d="M5 4h14"/></svg>',
    up: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M12 19V5"/><path d="m5 12 7-7 7 7"/></svg>',
    pause: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><rect x="6" y="4" width="4" height="16"/><rect x="14" y="4" width="4" height="16"/></svg>',
    play: '<svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor"><polygon points="6 4 20 12 6 20 6 4"/></svg>',
    cancel: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>',
    trash: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6m3 0V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/></svg>',
    retry: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M21 12a9 9 0 1 1-2.64-6.36"/><path d="M21 3v6h-6"/></svg>',
    folder: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg>',
  };

  function showToast(msg) {
    els.toast.textContent = msg;
    els.toast.classList.add("show");
    clearTimeout(els.toast._t);
    els.toast._t = setTimeout(() => els.toast.classList.remove("show"), 2600);
  }

  function moveNavIndicator(tabBtn) {
    if (!tabBtn) return;
    els.navIndicator.style.width = `${tabBtn.offsetWidth}px`;
    els.navIndicator.style.transform = `translateX(${tabBtn.offsetLeft - 4}px)`;
  }

  let activeExploreTabId = null;

  function isPlaylistUrl(urlStr) {
    const u = (urlStr || "").toLowerCase();
    return u.includes("list=") || u.includes("/playlist") || u.includes("/sets/") || /youtube\.com\/@[^/]+\/videos/.test(u);
  }

  function sendExploreViewport() {
    if (state.tab !== "explore" || !els.exploreViewport) return;
    const api = window.pywebview && window.pywebview.api;
    if (!api || typeof api.browser_set_viewport !== "function") return;
    const rect = els.exploreViewport.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    api.browser_set_viewport(rect.left, rect.top, rect.width, rect.height);
  }

  function renderBrowserTabs(tabs) {
    if (!els.exploreTabs || !Array.isArray(tabs)) return;
    els.exploreTabs.replaceChildren();
    let activeTab = null;

    tabs.forEach((t) => {
      if (t.active) activeTab = t;
      const tabEl = document.createElement("div");
      tabEl.className = "exp-tab" + (t.active ? " active" : "");
      tabEl.title = t.title || t.url || "Início";

      const titleEl = document.createElement("span");
      titleEl.className = "exp-tab-title";
      titleEl.textContent = t.title || (t.is_home ? "Início" : "Nova aba");
      tabEl.appendChild(titleEl);

      const closeBtn = document.createElement("button");
      closeBtn.type = "button";
      closeBtn.className = "exp-tab-close";
      closeBtn.textContent = "×";
      closeBtn.title = i18n.t("exp.close_tab");
      closeBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        if (window.pywebview && window.pywebview.api) {
          window.pywebview.api.browser_tab_close(t.id);
        }
      });
      tabEl.appendChild(closeBtn);

      tabEl.addEventListener("click", () => {
        if (window.pywebview && window.pywebview.api) {
          window.pywebview.api.browser_tab_switch(t.id);
        }
      });
      els.exploreTabs.appendChild(tabEl);
    });

    activeExploreTabId = activeTab ? activeTab.id : null;
    if (activeTab) {
      const curUrl = activeTab.is_home ? "" : (activeTab.url || "");
      if (els.exploreOmnibox && document.activeElement !== els.exploreOmnibox) {
        els.exploreOmnibox.value = curUrl;
      }
      if (els.btnExpPlaylist) {
        els.btnExpPlaylist.style.display = isPlaylistUrl(curUrl) ? "inline-flex" : "none";
      }
    }
  }

  function focusOmnibox() {
    if (!els.exploreOmnibox) return;
    if (state.tab !== "explore") switchTab("explore");
    setTimeout(() => {
      els.exploreOmnibox.focus();
      els.exploreOmnibox.select();
    }, 10);
  }

  function triggerBrowserDownload(formato, isPlaylist) {
    const api = window.pywebview && window.pywebview.api;
    if (!api) return;
    const cliente = els.exploreDest ? els.exploreDest.value : "";
    api.browser_download(formato, cliente, Boolean(isPlaylist), 0);
  }

  async function refreshCookieSessions() {
    if (!els.cookieSessions || !window.pywebview || !window.pywebview.api) return;
    if (typeof window.pywebview.api.get_cookie_sessions !== "function") return;
    try {
      const list = await window.pywebview.api.get_cookie_sessions();
      els.cookieSessions.replaceChildren();
      if (!Array.isArray(list) || list.length === 0) return;

      const labelMap = {
        youtube: "YT",
        instagram: "IG",
        facebook: "FB",
        tiktok: "TT",
        soundcloud: "SC",
      };
      list.forEach((s) => {
        const b = document.createElement("span");
        const st = String(s.status || "").toLowerCase();
        let cls = "sess-badge";
        if (st.includes("ok") || st.includes("ativ") || st.includes("valid") || st.includes("logad")) {
          cls += " ok";
        } else if (st.includes("expir") || st.includes("inativ") || st.includes("erro")) {
          cls += " err";
        } else if (st.includes("parci") || st.includes("avis") || st.includes("alert")) {
          cls += " warn";
        }
        b.className = cls;
        const key = String(s.plataforma || "").toLowerCase();
        const short = labelMap[key] || String(s.plataforma || "?").toUpperCase();
        b.textContent = `${short}: ${s.status}`;
        b.title = s.detalhe || `${s.plataforma}: ${s.status}`;
        els.cookieSessions.appendChild(b);
      });
    } catch (_) {}
  }

  function switchTab(name) {
    state.tab = name;
    els.tabs.forEach((btn) => {
      const active = btn.dataset.tab === name;
      btn.classList.toggle("active", active);
      if (active) moveNavIndicator(btn);
    });
    Object.entries(els.views).forEach(([k, v]) => {
      if (v) v.classList.toggle("active", k === name);
    });
    const api = window.pywebview && window.pywebview.api;
    if (api && typeof api.main_tab_changed === "function") {
      api.main_tab_changed(name);
    }
    if (name === "explore") {
      requestAnimationFrame(() => {
        sendExploreViewport();
        setTimeout(sendExploreViewport, 60);
      });
      refreshCookieSessions();
      refreshExploreDestinations();
    }
  }

  function applyConfigToUI(cfg) {
    state.cfg = cfg;
    const pastaNome = (cfg.quick_download_dir || "downloads_rapidos").split(/[\\/]/).pop();
    if (cfg.clipboard_mode === "popup") {
      els.clipStatusText.textContent = i18n.t("url.clip_popup", { dir: pastaNome });
    } else if (cfg.clipboard_mode === "silent") {
      els.clipStatusText.textContent = i18n.t("url.clip_silent", {
        fmt: cfg.default_quick_format,
        dir: pastaNome,
      });
    } else {
      els.clipStatusText.textContent = i18n.t("url.clip_off");
    }

    document.querySelectorAll("#cfgClipMode .seg-opt").forEach((b) => {
      b.classList.toggle("active", b.dataset.mode === cfg.clipboard_mode);
    });
    document.querySelectorAll("#cfgQuickFmt .seg-opt").forEach((b) => {
      b.classList.toggle("active", b.dataset.qfmt === cfg.default_quick_format);
    });
    document.querySelectorAll("#cfgWorkers .seg-opt").forEach((b) => {
      b.classList.toggle("active", Number(b.dataset.w) === Number(cfg.max_concurrent_downloads));
    });
    els.cfgQuickDir.value = cfg.quick_download_dir || "";
    els.cfgTray.checked = Boolean(cfg.close_to_tray);
    els.cfgFallbackAudio.checked = Boolean(cfg.fallback_direct_audio);
    if (cfg.theme === "dark" || cfg.theme === "light") {
      document.documentElement.dataset.theme = cfg.theme;
    }
    document.querySelectorAll("#cfgMp3Bitrate .seg-opt").forEach((b) => {
      b.classList.toggle("active", b.dataset.br === (cfg.mp3_bitrate || "192k"));
    });
    document.querySelectorAll("#cfgMp4Height .seg-opt").forEach((b) => {
      b.classList.toggle("active", Number(b.dataset.h) === Number(cfg.mp4_max_height || 720));
    });
    if (els.cfgAgyModel && document.activeElement !== els.cfgAgyModel) {
      els.cfgAgyModel.value = cfg.agy_model || "";
    }
  }

  function itemMatchesFilter(item) {
    if (state.dlFilter === "active") {
      return item.status === "NA FILA" || item.status === "BAIXANDO" || item.status === "PAUSADO";
    }
    if (state.dlFilter === "done") return item.status === "CONCLUÍDO";
    if (state.dlFilter === "error") return item.status === "ERRO" || item.status === "CANCELADO";
    return true;
  }

  function applyFilterVisibility() {
    cardNodes.forEach((card, id) => {
      const it = state.items.get(id);
      card.style.display = !it || itemMatchesFilter(it) ? "" : "none";
    });
  }

  function applyQueueState(paused) {
    state.queuePaused = Boolean(paused);
    els.btnToggleQueue.textContent = state.queuePaused
      ? i18n.t("dl.resume_queue")
      : i18n.t("dl.pause_queue");
    els.btnToggleQueue.classList.toggle("accent-soft", state.queuePaused);
    renderHeaderCount();
  }

  function statusClass(st) {
    if (st === "BAIXANDO") return "st-down";
    if (st === "PAUSADO") return "st-paused";
    if (st === "CONCLUÍDO") return "st-ok";
    if (st === "ERRO" || st === "CANCELADO") return "st-err";
    return "st-queue";
  }

  function renderHeaderCount() {
    let ativos = 0;
    let erros = 0;
    state.items.forEach((it) => {
      if (it.status === "NA FILA" || it.status === "BAIXANDO" || it.status === "PAUSADO") ativos += 1;
      if (it.status === "ERRO") erros += 1;
    });
    if (els.btnRetryAll) {
      els.btnRetryAll.style.display = erros > 0 ? "inline-flex" : "none";
      if (erros > 0) els.btnRetryAll.textContent = `Retentar Erros (${erros})`;
    }
    const total = state.items.size;
    const badgeText = String(ativos > 0 ? ativos : total);
    let titleText;
    let subText;
    let emptyDisplay;

    if (total === 0) {
      titleText = "Fila de Downloads";
      subText = "Nenhum item na fila no momento";
      emptyDisplay = "flex";
    } else {
      emptyDisplay = "none";
      if (state.queuePaused && ativos > 0) {
        titleText = `Fila pausada (${ativos} aguardando)`;
      } else {
        titleText = ativos > 0 ? `${ativos} em andamento/fila` : "Fila concluída";
      }
      subText = `${total} ${total === 1 ? "item registrado" : "itens registrados"}`;
    }

    if (lastHeader.badge !== badgeText) {
      els.dlBadge.textContent = badgeText;
      lastHeader.badge = badgeText;
    }
    if (lastHeader.title !== titleText) {
      els.dlSummaryTitle.textContent = titleText;
      lastHeader.title = titleText;
    }
    if (lastHeader.sub !== subText) {
      els.dlSummarySub.textContent = subText;
      lastHeader.sub = subText;
    }
    if (lastHeader.empty !== emptyDisplay) {
      els.dlEmpty.style.display = emptyDisplay;
      lastHeader.empty = emptyDisplay;
    }

    const hiddenCount = total - cardNodes.size;
    const capText = hiddenCount > 0 ? `+${hiddenCount} ${hiddenCount === 1 ? "item" : "itens"} na fila` : "";
    if (lastHeader.capText !== capText) {
      capNote.textContent = capText;
      capNote.style.display = hiddenCount > 0 ? "block" : "none";
      lastHeader.capText = capText;
    }
  }

  function mkMiniBtn(iconHtml, title, danger, action) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "mini-btn" + (danger ? " danger" : "");
    b.title = title;
    b.dataset.action = action;
    b.innerHTML = iconHtml;
    return b;
  }

  function renderCardActions(container, item) {
    container.textContent = "";
    const frag = document.createDocumentFragment();
    const chip = document.createElement("span");
    chip.className = `status-chip ${statusClass(item.status)}`;
    chip.textContent = item.status;
    frag.appendChild(chip);

    if (item.status === "NA FILA") {
      frag.appendChild(mkMiniBtn(ICONS.top, "Empurrar para o topo", false, "move_top"));
      frag.appendChild(mkMiniBtn(ICONS.up, "Subir uma posição", false, "move_up"));
      frag.appendChild(mkMiniBtn(ICONS.pause, "Pausar item", false, "pause_item"));
      frag.appendChild(mkMiniBtn(ICONS.cancel, "Cancelar", true, "cancel_item"));
      frag.appendChild(mkMiniBtn(ICONS.trash, "Excluir da fila", true, "delete_item"));
    } else if (item.status === "PAUSADO") {
      frag.appendChild(mkMiniBtn(ICONS.play, "Retomar item", false, "resume_item"));
      frag.appendChild(mkMiniBtn(ICONS.top, "Empurrar para o topo", false, "move_top"));
      frag.appendChild(mkMiniBtn(ICONS.trash, "Excluir da fila", true, "delete_item"));
    } else if (item.status === "BAIXANDO") {
      frag.appendChild(mkMiniBtn(ICONS.cancel, "Cancelar download", true, "cancel_item"));
    } else if (item.status === "CONCLUÍDO") {
      frag.appendChild(mkMiniBtn(ICONS.folder, "Abrir pasta", false, "open_folder"));
      frag.appendChild(mkMiniBtn(ICONS.trash, "Remover da lista", true, "delete_item"));
    } else {
      frag.appendChild(mkMiniBtn(ICONS.retry, "Tentar novamente", false, "retry_item"));
      frag.appendChild(mkMiniBtn(ICONS.trash, "Excluir", true, "delete_item"));
    }

    container.appendChild(frag);
  }

  function createCardElement(item) {
    const card = document.createElement("div");
    card.className = "dl-item";
    card.id = `card-${item.id}`;
    card.dataset.id = String(item.id);
    card._itemId = item.id;

    const top = document.createElement("div");
    top.className = "dl-item-top";

    const meta = document.createElement("div");
    meta.className = "dl-meta";

    const tag = document.createElement("span");
    tag.className = "tag";
    tag.textContent = `${item.plataforma} · ${item.formato}`;

    const url = document.createElement("span");
    url.className = "dl-url";
    url.title = item.url || "";
    url.textContent = item.url || "";

    meta.appendChild(tag);
    meta.appendChild(url);

    const right = document.createElement("div");
    right.className = "dl-right";

    top.appendChild(meta);
    top.appendChild(right);

    const msg = document.createElement("div");
    msg.className = "dl-msg";

    const track = document.createElement("div");
    track.className = "prog-track";

    const fill = document.createElement("div");
    fill.className = "prog-fill";
    track.appendChild(fill);

    card.appendChild(top);
    card.appendChild(msg);
    card.appendChild(track);

    card._refs = { msg, fill, right, tag, url };
    card._lastMsg = null;
    card._lastPct = -1;
    card._lastStatus = null;
    card._lastPasta = null;
    return card;
  }

  function updateCardElement(card, item) {
    const refs = card._refs;
    const displayLabel = item.titulo_exibicao || item.url || "";
    if (refs.url.textContent !== displayLabel) {
      refs.url.textContent = displayLabel;
      refs.url.title = item.url || displayLabel;
    }
    card.style.display = itemMatchesFilter(item) ? "" : "none";
    const msgText = item.mensagem || "";
    if (card._lastMsg !== msgText) {
      refs.msg.textContent = msgText;
      card._lastMsg = msgText;
    }

    const pct = Math.max(0, Math.min(1, Number(item.progresso) || 0));
    const pctRounded = Math.round(pct * 100);
    if (card._lastPct !== pctRounded) {
      refs.fill.style.transform = `scaleX(${pctRounded / 100})`;
      card._lastPct = pctRounded;
    }

    const pasta = item.pasta || "";
    if (card._lastStatus !== item.status || (item.status === "CONCLUÍDO" && card._lastPasta !== pasta)) {
      renderCardActions(refs.right, item);
      card._lastStatus = item.status;
      card._lastPasta = pasta;
    }
  }

  function upsertItem(item, batchFrag) {
    state.items.set(item.id, item);
    let card = cardNodes.get(item.id);
    if (!card) {
      if (cardNodes.size >= MAX_RENDERED_ITEMS) {
        if (!batchFrag) renderHeaderCount();
        return;
      }
      card = createCardElement(item);
      cardNodes.set(item.id, card);
      updateCardElement(card, item);
      if (batchFrag) {
        batchFrag.appendChild(card);
      } else {
        els.dlList.insertBefore(card, capNote);
      }
    } else {
      updateCardElement(card, item);
    }
    if (!batchFrag) renderHeaderCount();
  }

  function fillRenderedCap() {
    if (cardNodes.size >= MAX_RENDERED_ITEMS || state.items.size <= cardNodes.size) return;
    const frag = document.createDocumentFragment();
    for (const [id, it] of state.items) {
      if (cardNodes.size >= MAX_RENDERED_ITEMS) break;
      if (!cardNodes.has(id)) {
        const card = createCardElement(it);
        cardNodes.set(id, card);
        updateCardElement(card, it);
        frag.appendChild(card);
      }
    }
    if (frag.childNodes.length > 0) {
      els.dlList.insertBefore(frag, capNote);
    }
  }

  function removeItem(itemId) {
    state.items.delete(itemId);
    const card = cardNodes.get(itemId);
    if (card) {
      cardNodes.delete(itemId);
      card.remove();
      fillRenderedCap();
    }
    renderHeaderCount();
  }

  function reorderItems(ids) {
    if (!Array.isArray(ids)) return;
    const frag = document.createDocumentFragment();
    let moved = 0;
    ids.forEach((id) => {
      const card = cardNodes.get(id);
      if (card) {
        frag.appendChild(card);
        moved += 1;
      }
    });
    if (moved > 0) {
      els.dlList.insertBefore(frag, capNote);
    }
  }

  els.dlList.addEventListener("click", (e) => {
    const btn = e.target.closest("button[data-action]");
    if (!btn) return;
    const card = btn.closest(".dl-item");
    if (!card) return;
    const id = card._itemId;
    const action = btn.dataset.action;
    const api = window.pywebview && window.pywebview.api;
    if (!api) return;

    if (action === "open_folder") {
      const item = state.items.get(id);
      if (item) api.open_folder(item.pasta);
    } else if (typeof api[action] === "function") {
      api[action](id);
    }
  });

  window.__lanapp = {
    onItem: (item) => upsertItem(item, null),
    onRemoved: removeItem,
    onOrder: reorderItems,
    onQueueState: (s) => applyQueueState(s && s.paused),
    onConfig: applyConfigToUI,
    onToast: showToast,
    switchTab,
    onBrowserTabs: renderBrowserTabs,
    focusOmnibox,
    shortcutDownload: (fmt) => triggerBrowserDownload(fmt || "MP3", false),
    refreshCookieSessions,
  };

  els.tabs.forEach((btn) => btn.addEventListener("click", () => switchTab(btn.dataset.tab)));
  window.addEventListener("resize", () => {
    moveNavIndicator(document.querySelector(".seg-tab.active"));
    sendExploreViewport();
  });

  if (els.exploreViewport && typeof ResizeObserver !== "undefined") {
    const ro = new ResizeObserver(() => sendExploreViewport());
    ro.observe(els.exploreViewport);
  }

  document.getElementById("btnTabNew").addEventListener("click", () => {
    if (window.pywebview && window.pywebview.api) window.pywebview.api.browser_tab_new();
  });
  document.getElementById("btnNavBack").addEventListener("click", () => {
    if (window.pywebview && window.pywebview.api) window.pywebview.api.browser_back();
  });
  document.getElementById("btnNavForward").addEventListener("click", () => {
    if (window.pywebview && window.pywebview.api) window.pywebview.api.browser_forward();
  });
  document.getElementById("btnNavReload").addEventListener("click", () => {
    if (window.pywebview && window.pywebview.api) window.pywebview.api.browser_reload();
  });
  document.getElementById("btnNavHome").addEventListener("click", () => {
    if (window.pywebview && window.pywebview.api) window.pywebview.api.browser_home();
  });
  if (els.exploreOmnibox) {
    els.exploreOmnibox.addEventListener("focus", () => els.exploreOmnibox.select());
    els.exploreOmnibox.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        const val = els.exploreOmnibox.value.trim();
        if (window.pywebview && window.pywebview.api) {
          window.pywebview.api.browser_navigate(val);
        }
        els.exploreOmnibox.blur();
      } else if (e.key === "Escape") {
        els.exploreOmnibox.blur();
      }
    });
  }
  if (els.exploreDest) {
    els.exploreDest.addEventListener("focus", refreshExploreDestinations);
  }
  document.getElementById("btnExpMp3").addEventListener("click", () => triggerBrowserDownload("MP3", false));
  document.getElementById("btnExpMp4").addEventListener("click", () => triggerBrowserDownload("MP4", false));
  if (els.btnExpPlaylist) {
    els.btnExpPlaylist.addEventListener("click", () => triggerBrowserDownload("MP3", true));
  }
  document.getElementById("btnExpCookies").addEventListener("click", () => {
    if (window.pywebview && window.pywebview.api) {
      window.pywebview.api.browser_sync_cookies();
    }
  });

  // Atalhos espelhados na UI principal quando na aba Explorar
  window.addEventListener("keydown", (e) => {
    if (state.tab !== "explore") return;
    const api = window.pywebview && window.pywebview.api;
    if (!api) return;
    const k = (e.key || "").toLowerCase();
    const activeEl = document.activeElement;
    const inEditable = activeEl && (activeEl.tagName === "INPUT" || activeEl.tagName === "TEXTAREA" || activeEl.isContentEditable);

    const modPressed = IS_MAC ? e.metaKey : e.ctrlKey;

    if (modPressed && !e.altKey && !e.shiftKey && k === "l") {
      e.preventDefault();
      focusOmnibox();
    } else if (modPressed && !e.altKey && !e.shiftKey && k === "t") {
      e.preventDefault();
      api.browser_tab_new();
    } else if (modPressed && !e.altKey && !e.shiftKey && k === "w") {
      e.preventDefault();
      if (activeExploreTabId != null) api.browser_tab_close(activeExploreTabId);
    } else if (modPressed && !e.altKey && e.key === "Tab") {
      e.preventDefault();
      api.browser_tab_cycle(e.shiftKey ? -1 : 1);
    } else if (modPressed && e.shiftKey && !e.altKey && k === "m") {
      e.preventDefault();
      triggerBrowserDownload("MP3", false);
    } else if (modPressed && e.shiftKey && !e.altKey && k === "v") {
      if (inEditable) return;
      e.preventDefault();
      triggerBrowserDownload("MP4", false);
    } else if (e.altKey && !modPressed && e.key === "ArrowLeft") {
      e.preventDefault();
      api.browser_back();
    } else if (e.altKey && !modPressed && e.key === "ArrowRight") {
      e.preventDefault();
      api.browser_forward();
    }
  });

  document.querySelectorAll("#fmtControl .seg-opt").forEach((b) => {
    b.addEventListener("click", () => {
      state.formato = b.dataset.fmt;
      document.querySelectorAll("#fmtControl .seg-opt").forEach((x) => x.classList.toggle("active", x === b));
    });
  });

  document.getElementById("btnTheme").addEventListener("click", () => {
    const html = document.documentElement;
    const next = html.dataset.theme === "dark" ? "light" : "dark";
    html.dataset.theme = next;
    if (window.pywebview && window.pywebview.api) {
      window.pywebview.api.update_config({ theme: next });
    }
  });

  document.getElementById("btnQuickDir").addEventListener("click", () => window.pywebview.api.open_quick_dir());
  document.getElementById("btnClientsDir").addEventListener("click", () => window.pywebview.api.open_clients_dir());

  document.getElementById("btnPaste").addEventListener("click", async () => {
    const txt = await window.pywebview.api.paste_clipboard();
    if (txt) {
      els.linksBox.value = (els.linksBox.value ? els.linksBox.value.trimEnd() + "\n" : "") + txt;
    } else {
      showToast("Nenhum link encontrado na área de transferência");
    }
  });

  document.getElementById("btnClear").addEventListener("click", () => {
    els.linksBox.value = "";
  });

  const chkPlaylist = document.getElementById("chkPlaylist");
  const plLimitOpts = document.getElementById("plLimitOpts");
  const plCustomLimit = document.getElementById("plCustomLimit");

  chkPlaylist.addEventListener("change", () => {
    const on = chkPlaylist.checked;
    plLimitOpts.style.display = on ? "inline-flex" : "none";
    plCustomLimit.style.display = on && state.plMode === "custom" ? "block" : "none";
  });

  document.querySelectorAll("#plLimitOpts .seg-opt").forEach((b) => {
    b.addEventListener("click", () => {
      state.plMode = b.dataset.pl;
      document.querySelectorAll("#plLimitOpts .seg-opt").forEach((x) => x.classList.toggle("active", x === b));
      plCustomLimit.style.display = chkPlaylist.checked && state.plMode === "custom" ? "block" : "none";
    });
  });

  document.getElementById("btnStart").addEventListener("click", async () => {
    const expandPl = chkPlaylist.checked;
    let plLimit = 0;
    if (expandPl) {
      plLimit = state.plMode === "custom" ? Math.max(1, Number(plCustomLimit.value) || 20) : Number(state.plMode);
    }
    const count = await window.pywebview.api.enqueue_manual(
      els.linksBox.value,
      els.clientName.value,
      state.formato,
      expandPl,
      plLimit
    );
    if (!count) {
      showToast("Cole pelo menos um link válido");
      return;
    }
    showToast(expandPl ? "Processando solicitação..." : `${count} ${count === 1 ? "link adicionado" : "links adicionados"} à fila`);
    switchTab("downloads");
  });

  els.btnToggleQueue.addEventListener("click", async () => {
    if (state.queuePaused) {
      await window.pywebview.api.resume_queue();
    } else {
      await window.pywebview.api.pause_queue();
    }
  });

  document.getElementById("btnClearDone").addEventListener("click", async () => {
    await window.pywebview.api.clear_completed();
  });

  if (els.btnRetryAll) {
    els.btnRetryAll.addEventListener("click", async () => {
      const n = await window.pywebview.api.retry_all_failed();
      showToast(n > 0 ? `${n} item(ns) re-enfileirado(s)` : "Nenhum erro para retentar");
    });
  }

  document.querySelectorAll("#dlFilters .seg-opt").forEach((b) => {
    b.addEventListener("click", () => {
      state.dlFilter = b.dataset.filter || "all";
      document.querySelectorAll("#dlFilters .seg-opt").forEach((x) => x.classList.toggle("active", x === b));
      applyFilterVisibility();
    });
  });

  document.querySelectorAll("#cfgMp3Bitrate .seg-opt").forEach((b) => {
    b.addEventListener("click", () => window.pywebview.api.update_config({ mp3_bitrate: b.dataset.br }));
  });
  document.querySelectorAll("#cfgMp4Height .seg-opt").forEach((b) => {
    b.addEventListener("click", () => window.pywebview.api.update_config({ mp4_max_height: Number(b.dataset.h) }));
  });
  document.getElementById("btnSaveAgyModel").addEventListener("click", () => {
    window.pywebview.api.update_config({ agy_model: els.cfgAgyModel.value.trim() });
    showToast("Modelo agy atualizado!");
  });

  async function refreshExploreDestinations() {
    if (!els.exploreDest || !window.pywebview || !window.pywebview.api) return;
    try {
      const prev = els.exploreDest.value;
      const list = await window.pywebview.api.get_clients();
      els.exploreDest.replaceChildren();
      const quick = document.createElement("option");
      quick.value = "";
      quick.textContent = "Rápidos";
      els.exploreDest.appendChild(quick);
      (list || []).forEach((c) => {
        const opt = document.createElement("option");
        opt.value = c;
        opt.textContent = c;
        els.exploreDest.appendChild(opt);
      });
      els.exploreDest.value = prev;
    } catch (_) {}
  }

  async function refreshClientsList() {
    if (!els.clientsList || !window.pywebview || !window.pywebview.api) return;
    try {
      const list = await window.pywebview.api.get_clients();
      els.clientsList.replaceChildren();
      (list || []).forEach((c) => {
        const opt = document.createElement("option");
        opt.value = c;
        els.clientsList.appendChild(opt);
      });
    } catch (_) {}
  }

  document.getElementById("btnCheckDiag").addEventListener("click", async () => {
    els.diagGrid.innerHTML = '<span class="diag-badge">Verificando...</span>';
    try {
      const d = await window.pywebview.api.get_diagnostics();
      els.diagGrid.replaceChildren();
      const mk = (ok, label) => {
        const s = document.createElement("span");
        s.className = "diag-badge " + (ok ? "ok" : "err");
        s.textContent = label;
        return s;
      };
      els.diagGrid.appendChild(mk(d.agy_ok, `agy CLI: ${d.agy_detail}`));
      els.diagGrid.appendChild(mk(d.ytdlp_ok, `yt-dlp: ${d.ytdlp_detail}`));
      els.diagGrid.appendChild(mk(d.ffmpeg_ok, `ffmpeg: ${d.ffmpeg_detail}`));
      els.diagGrid.appendChild(mk(d.node_ok, d.node_ok ? "Node.js: OK" : "Node.js: ausente"));
      els.diagGrid.appendChild(mk(d.gpu_encoder !== "indisponível", `GPU: ${d.gpu_encoder}`));
    } catch (e) {
      els.diagGrid.innerHTML = '<span class="diag-badge err">Erro ao verificar sistema</span>';
    }
  });

  document.getElementById("btnCleanup").addEventListener("click", async () => {
    try {
      const r = await window.pywebview.api.cleanup_storage();
      showToast(`Cache limpo & RAM otimizada (${r.freed_mb} MB liberados)`);
    } catch (_) {
      showToast("Erro ao limpar cache");
    }
  });

  document.querySelectorAll("#cfgClipMode .seg-opt").forEach((b) => {
    b.addEventListener("click", () => window.pywebview.api.update_config({ clipboard_mode: b.dataset.mode }));
  });
  document.querySelectorAll("#cfgQuickFmt .seg-opt").forEach((b) => {
    b.addEventListener("click", () => window.pywebview.api.update_config({ default_quick_format: b.dataset.qfmt }));
  });
  document.querySelectorAll("#cfgWorkers .seg-opt").forEach((b) => {
    b.addEventListener("click", () => window.pywebview.api.update_config({ max_concurrent_downloads: Number(b.dataset.w) }));
  });
  document.getElementById("btnPickQuickDir").addEventListener("click", async () => {
    const path = await window.pywebview.api.pick_quick_dir();
    if (path) els.cfgQuickDir.value = path;
  });
  els.cfgTray.addEventListener("change", () => {
    window.pywebview.api.update_config({ close_to_tray: els.cfgTray.checked });
  });
  els.cfgFallbackAudio.addEventListener("change", () => {
    window.pywebview.api.update_config({ fallback_direct_audio: els.cfgFallbackAudio.checked });
  });

  async function init() {
    moveNavIndicator(document.querySelector(".seg-tab.active"));
    if (initialized || !window.pywebview || !window.pywebview.api) return;
    initialized = true;
    const data = await window.pywebview.api.get_state();
    if (data.cfg) applyConfigToUI(data.cfg);
    applyQueueState(data.queue_paused);
    if (Array.isArray(data.items) && data.items.length > 0) {
      const frag = document.createDocumentFragment();
      data.items.forEach((it) => upsertItem(it, frag));
      if (frag.childNodes.length > 0) {
        els.dlList.insertBefore(frag, capNote);
      }
      renderHeaderCount();
    }
    refreshClientsList();
  }

  // Apply i18n + OS-aware shortcuts on initial load
  i18n.apply();

  const langSelect = document.getElementById("langSelect");
  if (langSelect) {
    langSelect.addEventListener("change", () => {
      i18n.setLang(langSelect.value);
    });
  }
  document.querySelectorAll("#cfgLang .seg-opt").forEach((b) => {
    b.addEventListener("click", () => {
      i18n.setLang(b.dataset.lang);
    });
  });

  window.addEventListener("lanapp:langchange", () => {
    if (state.cfg) applyConfigToUI(state.cfg);
    applyQueueState(state.queuePaused);
    renderHeaderCount();
    moveNavIndicator(document.querySelector(".seg-tab.active"));
  });

  // Register Service Worker only on http/https (skip wry:/file: desktop WebView)
  if (
    "serviceWorker" in navigator &&
    (window.location.protocol === "http:" || window.location.protocol === "https:")
  ) {
    window.addEventListener("load", () => {
      navigator.serviceWorker.register("sw.js").catch(() => undefined);
    });
  }

  window.addEventListener("pywebviewready", init);
  if (window.pywebview) init();
})();
