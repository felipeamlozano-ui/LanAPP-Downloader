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
      studio: document.getElementById("view-studio"),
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
    cfgPhotoDir: document.getElementById("cfgPhotoDir"),
    studioDest: document.getElementById("studioDest"),
    studioList: document.getElementById("studioList"),
    studioEmpty: document.getElementById("studioEmpty"),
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
    if (name === "studio") {
      refreshStudioDestinations();
      refreshStudioJobs();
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
    if (els.cfgPhotoDir) {
      els.cfgPhotoDir.value = cfg.photo_output_dir || "";
    }
    document.querySelectorAll("#cfgPhotoAi .seg-opt").forEach((b) => {
      b.classList.toggle("active", b.dataset.pai === (cfg.photo_ai_mode || "hybrid"));
    });
    if (cfg.photo_default_bg) {
      studioState.bg = cfg.photo_default_bg;
      document.querySelectorAll("#studioBgControl .seg-opt").forEach((b) => {
        b.classList.toggle("active", b.dataset.sbg === studioState.bg);
      });
    }
    if (cfg.photo_ai_mode) {
      studioState.aiMode = cfg.photo_ai_mode;
      document.querySelectorAll("#studioAiControl .seg-opt").forEach((b) => {
        b.classList.toggle("active", b.dataset.sai === studioState.aiMode);
      });
    }
    if (cfg.photo_dpi) {
      studioState.dpi = Number(cfg.photo_dpi) === 600 ? 600 : 300;
      document.querySelectorAll("#studioDpiControl .seg-opt").forEach((b) => {
        b.classList.toggle("active", Number(b.dataset.sdpi) === studioState.dpi);
      });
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
    onPhotoJob: (job) => upsertStudioJob(job),
    onPhotoRemoved: (id) => removeStudioJob(id),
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
      if (d.photo_engine) {
        els.diagGrid.appendChild(mk(
          d.photo_engine.skills_ready,
          `Estúdio Rust: ${d.photo_engine.rayon_threads} threads · Skills ${d.photo_engine.skills_ready ? "OK" : "pendentes"}`
        ));
      }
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
  const btnPickPhotoDir = document.getElementById("btnPickPhotoDir");
  if (btnPickPhotoDir) {
    btnPickPhotoDir.addEventListener("click", async () => {
      const p = await window.pywebview.api.photo_pick_output_dir();
      if (p && els.cfgPhotoDir) els.cfgPhotoDir.value = p;
    });
  }
  document.querySelectorAll("#cfgPhotoAi .seg-opt").forEach((b) => {
    b.addEventListener("click", () => {
      window.pywebview.api.update_config({ photo_ai_mode: b.dataset.pai });
    });
  });

  // =========================================================================
  // LanAPP Foto Studio (3x4 Profissional + Melhoria em Lote)
  // =========================================================================
  const studioState = {
    mode: "passport_3x4",
    aiMode: "hybrid",
    bg: "white",
    preset: "print_sharp",
    dpi: 300,
    upscale: false,
    targetRes: "8k",
    sheetFmt: "pdf",
    jobs: new Map(),
    selected: new Set(),
    cmpJobId: null,
    cropJobId: null,
    cropBg: "white",
    cropBox: { x: 0.2, y: 0.08, w: 0.6, h: 0.8 },
  };

  function studioPreviewUrl(id, kind) {
    return `http://lanapp.localhost/photo-preview/${encodeURIComponent(id)}/${kind}?t=${Date.now()}`;
  }

  async function refreshStudioDestinations() {
    if (!els.studioDest || !window.pywebview || !window.pywebview.api) return;
    try {
      const prev = els.studioDest.value;
      const list = await window.pywebview.api.get_clients();
      els.studioDest.replaceChildren();
      const def = document.createElement("option");
      def.value = "";
      def.textContent = i18n.t("studio.dest_default") || "Estúdio";
      els.studioDest.appendChild(def);
      (list || []).forEach((c) => {
        const opt = document.createElement("option");
        opt.value = c;
        opt.textContent = c;
        els.studioDest.appendChild(opt);
      });
      els.studioDest.value = prev;
    } catch (_) {}
  }

  async function refreshStudioJobs() {
    const api = window.pywebview && window.pywebview.api;
    if (!api || typeof api.photo_get_jobs !== "function") return;
    try {
      const list = await api.photo_get_jobs();
      if (Array.isArray(list)) {
        list.forEach((j) => upsertStudioJob(j));
      }
    } catch (_) {}
  }

  function removeStudioJob(id) {
    studioState.jobs.delete(id);
    studioState.selected.delete(id);
    const el = els.studioList && els.studioList.querySelector(`[data-pid="${id}"]`);
    if (el) el.remove();
    if (els.studioEmpty) {
      els.studioEmpty.style.display = studioState.jobs.size === 0 ? "flex" : "none";
    }
  }

  function upsertStudioJob(job) {
    if (!job || !job.id || !els.studioList) return;
    studioState.jobs.set(job.id, job);
    if (els.studioEmpty) els.studioEmpty.style.display = "none";

    let card = els.studioList.querySelector(`[data-pid="${job.id}"]`);
    if (!card) {
      card = document.createElement("div");
      card.className = "studio-item";
      card.dataset.pid = job.id;
      els.studioList.prepend(card);
    }

    const isDone = job.status === "done";
    const is3x4 = job.mode === "passport_3x4" || job.mode === "passport3x4";
    const thumbSrc = isDone ? studioPreviewUrl(job.id, "out") : studioPreviewUrl(job.id, "orig");
    const checked = studioState.selected.has(job.id) ? "checked" : "";
    const dpiPill = isDone
      ? `<span class="studio-pill ${job.low_res_warning ? "warn" : "ok"}">${job.dpi} DPI${job.low_res_warning ? " !" : " ✓"}</span>`
      : "";
    const msPill = job.elapsed_ms != null ? `<span class="studio-pill">${job.elapsed_ms} ms</span>` : "";
    const engPill = `<span class="studio-pill engine">${job.used_engine || "rust"}</span>`;
    const modePill = `<span class="studio-pill">${is3x4 ? "3×4" : (job.target_resolution ? job.target_resolution.toUpperCase() : "Lote")}</span>`;
    const pct = Math.max(0, Math.min(100, Math.round((job.progress || 0) * 100)));

    card.innerHTML = `
      <div class="studio-thumb-wrap">
        <img class="studio-thumb" src="${thumbSrc}" alt="" onerror="this.style.visibility='hidden'">
        ${isDone && is3x4 ? `<input type="checkbox" class="studio-sel" data-act="select" ${checked} title="Selecionar para folha de impressão">` : ""}
      </div>
      <div class="studio-item-body">
        <div class="studio-item-title" title="${escapeAttr(job.file_name)}">${escapeHtml(job.file_name)}</div>
        <div class="studio-meta">${modePill}${engPill}${dpiPill}${msPill}</div>
        <div class="studio-msg" title="${escapeAttr(job.message || "")}">${escapeHtml(job.message || "")}</div>
        <div class="studio-prog"><div style="width:${pct}%"></div></div>
        <div class="studio-item-actions">
          ${isDone ? `<button class="studio-mini-btn" data-act="compare">Comparar</button>` : ""}
          ${isDone && is3x4 ? `<button class="studio-mini-btn" data-act="print">Imprimir</button>` : ""}
          ${isDone && is3x4 ? `<button class="studio-mini-btn" data-act="regen" title="Gerar nova versão ignorando o cache">Refazer</button>` : ""}
          ${isDone && is3x4 ? `<button class="studio-mini-btn" data-act="crop">Ajustar 3×4</button>` : ""}
          ${isDone && job.output_path ? `<button class="studio-mini-btn" data-act="open">Pasta</button>` : ""}
          <button class="studio-mini-btn danger" data-act="remove">Remover</button>
        </div>
      </div>
    `;

    const sel = card.querySelector('[data-act="select"]');
    if (sel) {
      sel.addEventListener("change", () => {
        if (sel.checked) studioState.selected.add(job.id);
        else studioState.selected.delete(job.id);
      });
    }
    const btnCmp = card.querySelector('[data-act="compare"]');
    if (btnCmp) btnCmp.addEventListener("click", () => openCompareModal(job));
    const btnPrintOne = card.querySelector('[data-act="print"]');
    if (btnPrintOne) btnPrintOne.addEventListener("click", () => openPrintModal([job.id]));
    const btnRegen = card.querySelector('[data-act="regen"]');
    if (btnRegen) btnRegen.addEventListener("click", () => window.pywebview.api.photo_regenerate_job(job.id));
    const btnCrop = card.querySelector('[data-act="crop"]');
    if (btnCrop) btnCrop.addEventListener("click", () => openCropModal(job));
    const btnOpen = card.querySelector('[data-act="open"]');
    if (btnOpen) {
      btnOpen.addEventListener("click", () => {
        const folder = (job.output_path || "").replace(/[\\/][^\\/]+$/, "");
        if (folder) window.pywebview.api.open_folder(folder);
      });
    }
    const btnRm = card.querySelector('[data-act="remove"]');
    if (btnRm) {
      btnRm.addEventListener("click", () => window.pywebview.api.photo_remove_job(job.id));
    }
  }

  function escapeHtml(s) {
    return String(s || "").replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" }[c]));
  }
  function escapeAttr(s) {
    return escapeHtml(s).replace(/"/g, "&quot;");
  }

  async function enqueueStudioPaths(paths) {
    if (!Array.isArray(paths) || paths.length === 0) return;
    const opts = {
      mode: studioState.mode,
      ai_mode: studioState.aiMode,
      preset: studioState.preset,
      background: studioState.bg,
      dpi: studioState.dpi,
      output_dir: els.studioDest ? els.studioDest.value : "",
      output_format: "jpg",
      upscale_if_small: studioState.upscale,
      clothing: (document.getElementById("studioClothing") && document.getElementById("studioClothing").value) || "original",
      target_resolution: studioState.targetRes || "8k",
    };
    const added = await window.pywebview.api.photo_enqueue_batch(paths, opts);
    const n = Array.isArray(added) ? added.length : 0;
    showToast(n > 0 ? `${n} foto(s) enviada(s) ao Estúdio!` : "Nenhuma imagem compatível selecionada.");
  }

  function bindSegGroup(selector, dataKey, onPick) {
    document.querySelectorAll(`${selector} .seg-opt`).forEach((b) => {
      b.addEventListener("click", () => {
        document.querySelectorAll(`${selector} .seg-opt`).forEach((x) => x.classList.toggle("active", x === b));
        onPick(b.dataset[dataKey]);
      });
    });
  }

  bindSegGroup("#studioModeControl", "smode", (v) => {
    studioState.mode = v;
    const o3 = document.getElementById("studioOpts3x4");
    const oe = document.getElementById("studioOptsEnhance");
    if (o3) o3.style.display = v === "passport_3x4" ? "flex" : "none";
    if (oe) oe.style.display = v === "enhance_batch" ? "flex" : "none";
  });
  bindSegGroup("#studioAiControl", "sai", (v) => { studioState.aiMode = v; });
  bindSegGroup("#studioDpiControl", "sdpi", (v) => { studioState.dpi = Number(v) === 600 ? 600 : 300; });
  bindSegGroup("#studioBgControl", "sbg", (v) => { studioState.bg = v; });
  bindSegGroup("#studioPresetControl", "spreset", (v) => { studioState.preset = v; });
  bindSegGroup("#studioResControl", "sres", (v) => { studioState.targetRes = v; });
  bindSegGroup("#sheetFmtControl", "sfmt", (v) => { studioState.sheetFmt = v; });
  bindSegGroup("#cropBgControl", "cbg", (v) => { studioState.cropBg = v; });

  const chkUpscale = document.getElementById("chkStudioUpscale");
  if (chkUpscale) chkUpscale.addEventListener("change", () => { studioState.upscale = chkUpscale.checked; });

  const btnStudioPickFiles = document.getElementById("btnStudioPickFiles");
  if (btnStudioPickFiles) {
    btnStudioPickFiles.addEventListener("click", async () => {
      const files = await window.pywebview.api.photo_pick_files();
      await enqueueStudioPaths(files);
    });
  }
  const studioDropZone = document.getElementById("studioDropZone");
  if (studioDropZone) {
    studioDropZone.addEventListener("click", async (e) => {
      if (e.target.closest("button")) return;
      const files = await window.pywebview.api.photo_pick_files();
      await enqueueStudioPaths(files);
    });
    studioDropZone.addEventListener("dragover", (e) => {
      e.preventDefault();
      studioDropZone.classList.add("dragover");
    });
    studioDropZone.addEventListener("dragleave", () => studioDropZone.classList.remove("dragover"));
    studioDropZone.addEventListener("drop", async (e) => {
      e.preventDefault();
      studioDropZone.classList.remove("dragover");
      showToast("Use 'Selecionar Fotos' para importar em resolução original (cross-platform).");
    });
  }
  const btnStudioPickFolder = document.getElementById("btnStudioPickFolder");
  if (btnStudioPickFolder) {
    btnStudioPickFolder.addEventListener("click", async () => {
      const files = await window.pywebview.api.photo_pick_folder();
      await enqueueStudioPaths(files);
    });
  }
  const btnStudioOpenOut = document.getElementById("btnStudioOpenOut");
  if (btnStudioOpenOut) {
    btnStudioOpenOut.addEventListener("click", () => {
      window.pywebview.api.photo_open_output_dir(els.studioDest ? els.studioDest.value : "");
    });
  }
  const btnStudioClear = document.getElementById("btnStudioClear");
  if (btnStudioClear) {
    btnStudioClear.addEventListener("click", () => window.pywebview.api.photo_clear_done());
  }

  // Compare Modal (Side-by-Side default + Slider toggle for 1:1 batch comparison)
  const cmpModal = document.getElementById("studioCompareModal");
  const cmpSide = document.getElementById("cmpSideBySide");
  const cmpSideBefore = document.getElementById("cmpSideBefore");
  const cmpSideAfter = document.getElementById("cmpSideAfter");
  const cmpBefore = document.getElementById("cmpBefore");
  const cmpAfter = document.getElementById("cmpAfter");
  const cmpAfterWrap = document.getElementById("cmpAfterWrap");
  const cmpHandle = document.getElementById("cmpHandle");
  const cmpSlider = document.getElementById("cmpSlider");
  const cmpStage = document.getElementById("cmpStage");
  const btnCmpLayout = document.getElementById("btnCmpLayout");
  let cmpUseSlider = false;

  function applyCmpLayout() {
    if (cmpSide) cmpSide.style.display = cmpUseSlider ? "none" : "grid";
    if (cmpStage) cmpStage.style.display = cmpUseSlider ? "block" : "none";
    if (cmpSlider) cmpSlider.style.display = cmpUseSlider ? "block" : "none";
    if (btnCmpLayout) btnCmpLayout.textContent = cmpUseSlider ? "Lado a Lado" : "Slider";
  }

  function setCmpSplit(val) {
    const pct = Math.max(0, Math.min(100, Number(val)));
    if (cmpAfterWrap) cmpAfterWrap.style.clipPath = `inset(0 0 0 ${pct}%)`;
    if (cmpHandle) cmpHandle.style.left = `${pct}%`;
  }
  function openCompareModal(job) {
    if (!cmpModal) return;
    studioState.cmpJobId = job.id;
    const is3x4 = job.mode === "passport_3x4" || job.mode === "passport3x4";
    const origUrl = studioPreviewUrl(job.id, "orig");
    const outUrl = studioPreviewUrl(job.id, "out");
    document.getElementById("cmpTitle").textContent = `Comparar — ${job.file_name}`;
    document.getElementById("cmpSub").textContent = `${job.orig_w}×${job.orig_h} → ${job.out_w}×${job.out_h} px · ${job.dpi} DPI · ${job.used_engine}`;
    if (cmpSideBefore) cmpSideBefore.src = origUrl;
    if (cmpSideAfter) cmpSideAfter.src = outUrl;
    cmpBefore.src = origUrl;
    cmpAfter.src = outUrl;
    cmpSlider.value = "50";
    setCmpSplit(50);
    cmpStage.classList.remove("zoom");
    if (cmpSide) cmpSide.classList.remove("zoom");
    cmpUseSlider = !is3x4;
    applyCmpLayout();
    cmpModal.style.display = "flex";
  }
  const btnCmpRegen = document.getElementById("btnCmpRegen");
  if (btnCmpRegen) {
    btnCmpRegen.addEventListener("click", () => {
      if (!studioState.cmpJobId) return;
      cmpModal.style.display = "none";
      window.pywebview.api.photo_regenerate_job(studioState.cmpJobId);
      showToast("Gerando nova versão em estúdio...");
    });
  }
  if (btnCmpLayout) {
    btnCmpLayout.addEventListener("click", () => {
      cmpUseSlider = !cmpUseSlider;
      applyCmpLayout();
    });
  }
  if (cmpSlider) cmpSlider.addEventListener("input", () => setCmpSplit(cmpSlider.value));
  const btnCmpZoom = document.getElementById("btnCmpZoom");
  if (btnCmpZoom) {
    btnCmpZoom.addEventListener("click", () => {
      cmpStage.classList.toggle("zoom");
      if (cmpSide) cmpSide.classList.toggle("zoom");
      btnCmpZoom.textContent = cmpStage.classList.contains("zoom") ? "Ajustar" : "Zoom 100%";
    });
  }
  const btnCmpClose = document.getElementById("btnCmpClose");
  if (btnCmpClose) btnCmpClose.addEventListener("click", () => { cmpModal.style.display = "none"; });

  // Crop 3x4 Modal (Biometric Oval + Roll + Live Rust Re-render)
  const cropModal = document.getElementById("studioCropModal");
  const cropImg = document.getElementById("cropImg");
  const cropBoxEl = document.getElementById("cropBox");
  const cropRoll = document.getElementById("cropRoll");
  const cropRollVal = document.getElementById("cropRollVal");

  function syncCropBoxDom() {
    if (!cropBoxEl) return;
    const b = studioState.cropBox;
    cropBoxEl.style.left = `${b.x * 100}%`;
    cropBoxEl.style.top = `${b.y * 100}%`;
    cropBoxEl.style.width = `${b.w * 100}%`;
    cropBoxEl.style.height = `${b.h * 100}%`;
  }
  function openCropModal(job) {
    if (!cropModal) return;
    studioState.cropJobId = job.id;
    studioState.cropBg = job.background || "white";
    studioState.cropBox = job.head_box
      ? { ...job.head_box }
      : { x: 0.22, y: 0.08, w: 0.56, h: 0.70 };
    cropRoll.value = String(job.roll_deg || 0);
    cropRollVal.textContent = `${cropRoll.value}°`;
    document.querySelectorAll("#cropBgControl .seg-opt").forEach((b) => {
      b.classList.toggle("active", b.dataset.cbg === studioState.cropBg);
    });
    cropImg.src = studioPreviewUrl(job.id, "orig");
    cropModal.style.display = "flex";
    syncCropBoxDom();
  }
  if (cropRoll) {
    cropRoll.addEventListener("input", () => {
      cropRollVal.textContent = `${cropRoll.value}°`;
      cropImg.style.transform = `rotate(${cropRoll.value}deg)`;
    });
  }
  if (cropBoxEl) {
    let dragMode = null;
    let startX = 0, startY = 0, startBox = null;
    const stage = document.getElementById("cropStage");
    cropBoxEl.addEventListener("pointerdown", (e) => {
      dragMode = e.target.id === "cropResize" ? "resize" : "move";
      startX = e.clientX;
      startY = e.clientY;
      startBox = { ...studioState.cropBox };
      cropBoxEl.setPointerCapture(e.pointerId);
      e.preventDefault();
    });
    cropBoxEl.addEventListener("pointermove", (e) => {
      if (!dragMode || !stage) return;
      const rect = stage.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return;
      const dx = (e.clientX - startX) / rect.width;
      const dy = (e.clientY - startY) / rect.height;
      if (dragMode === "move") {
        studioState.cropBox.x = Math.max(0, Math.min(1 - startBox.w, startBox.x + dx));
        studioState.cropBox.y = Math.max(0, Math.min(1 - startBox.h, startBox.y + dy));
      } else {
        studioState.cropBox.w = Math.max(0.15, Math.min(1 - startBox.x, startBox.w + dx));
        studioState.cropBox.h = Math.max(0.18, Math.min(1 - startBox.y, startBox.h + dy));
      }
      syncCropBoxDom();
    });
    cropBoxEl.addEventListener("pointerup", () => { dragMode = null; });
  }
  const btnCropClose = document.getElementById("btnCropClose");
  if (btnCropClose) {
    btnCropClose.addEventListener("click", () => {
      cropImg.style.transform = "";
      cropModal.style.display = "none";
    });
  }
  const btnCropApply = document.getElementById("btnCropApply");
  if (btnCropApply) {
    btnCropApply.addEventListener("click", async () => {
      if (!studioState.cropJobId) return;
      try {
        await window.pywebview.api.photo_update_crop(
          studioState.cropJobId,
          studioState.cropBox,
          Number(cropRoll.value) || 0,
          studioState.cropBg
        );
        cropImg.style.transform = "";
        cropModal.style.display = "none";
        showToast("Corte 3×4 atualizado em Rust!");
      } catch (err) {
        showToast(`Erro ao atualizar corte: ${err.message || err}`);
      }
    });
  }

  // Print Preview Modal (A4 top row, 6x 3x4 cm side by side, matching Word layout)
  const sheetModal = document.getElementById("studioSheetModal");
  const btnStudioSheet = document.getElementById("btnStudioSheet");
  const printPrinterSel = document.getElementById("printPrinter");
  const printQtyInput = document.getElementById("printQtyInput");
  const printQualitySel = document.getElementById("printQuality");
  const printPaperSel = document.getElementById("printPaper");
  const printGapSel = document.getElementById("printGap");
  const printCopiesInput = document.getElementById("printCopies");
  const chkSheetCut = document.getElementById("chkSheetCut");
  const a4PreviewGrid = document.getElementById("a4PreviewGrid");
  const a4PreviewMeta = document.getElementById("a4PreviewMeta");
  let printActiveIds = [];

  function getSelected3x4Ids() {
    const picked = Array.from(studioState.selected).filter((id) => {
      const j = studioState.jobs.get(id);
      return j && j.status === "done" && (j.mode === "passport_3x4" || j.mode === "passport3x4");
    });
    if (picked.length > 0) return picked;
    const all = [];
    studioState.jobs.forEach((j, id) => {
      if (j.status === "done" && (j.mode === "passport_3x4" || j.mode === "passport3x4")) all.push(id);
    });
    return all;
  }

  function renderA4Preview() {
    if (!a4PreviewGrid || printActiveIds.length === 0) return;
    const qty = Math.max(1, Math.min(36, Number(printQtyInput.value) || 6));
    const gapMm = Number(printGapSel.value) || 0;
    const cut = chkSheetCut.checked;
    const gapPct = (gapMm / 180) * 100;

    a4PreviewGrid.style.gap = `${gapPct}%`;
    a4PreviewGrid.replaceChildren();
    for (let i = 0; i < qty; i++) {
      const jid = printActiveIds[i % printActiveIds.length];
      const slot = document.createElement("div");
      slot.className = "a4-slot" + (cut ? " cut" : "");
      const img = document.createElement("img");
      img.src = studioPreviewUrl(jid, "out");
      img.alt = "";
      slot.appendChild(img);
      a4PreviewGrid.appendChild(slot);
    }
    const rows = Math.ceil(qty / 6);
    if (a4PreviewMeta) {
      a4PreviewMeta.textContent = `A4 (210 × 297 mm) · ${qty} foto(s) × 3,0 × 4,0 cm · ${rows} linha(s)`;
    }
  }

  async function refreshPrinters() {
    if (!printPrinterSel || !window.pywebview || !window.pywebview.api) return;
    try {
      const prev = printPrinterSel.value;
      const list = await window.pywebview.api.photo_list_printers();
      printPrinterSel.replaceChildren();
      if (!Array.isArray(list) || list.length === 0) {
        const opt = document.createElement("option");
        opt.value = "";
        opt.textContent = "Nenhuma impressora encontrada";
        printPrinterSel.appendChild(opt);
        return;
      }
      let defName = "";
      list.forEach((p) => {
        const opt = document.createElement("option");
        opt.value = p.name;
        opt.textContent = p.is_default ? `${p.name} (Padrão)` : p.name;
        if (p.is_default) defName = p.name;
        printPrinterSel.appendChild(opt);
      });
      printPrinterSel.value = prev && list.some((p) => p.name === prev) ? prev : (defName || list[0].name);
    } catch (_) {}
  }

  function openPrintModal(ids) {
    if (!Array.isArray(ids) || ids.length === 0) {
      showToast("Conclua ao menos uma foto 3×4 primeiro.");
      return;
    }
    printActiveIds = ids;
    document.getElementById("sheetSelInfo").textContent = `${ids.length} foto(s) selecionada(s) · Layout A4 (6 por linha no topo, 3×4 cm reais)`;
    sheetModal.style.display = "flex";
    renderA4Preview();
    refreshPrinters();
  }

  if (btnStudioSheet) {
    btnStudioSheet.addEventListener("click", () => openPrintModal(getSelected3x4Ids()));
  }
  const btnSheetClose = document.getElementById("btnSheetClose");
  if (btnSheetClose) btnSheetClose.addEventListener("click", () => { sheetModal.style.display = "none"; });

  document.querySelectorAll("#printQtyQuick .seg-opt").forEach((b) => {
    b.addEventListener("click", () => {
      document.querySelectorAll("#printQtyQuick .seg-opt").forEach((x) => x.classList.toggle("active", x === b));
      printQtyInput.value = b.dataset.qty;
      renderA4Preview();
    });
  });
  if (printQtyInput) {
    printQtyInput.addEventListener("input", () => {
      document.querySelectorAll("#printQtyQuick .seg-opt").forEach((x) => {
        x.classList.toggle("active", x.dataset.qty === String(printQtyInput.value));
      });
      renderA4Preview();
    });
  }
  if (printGapSel) printGapSel.addEventListener("change", renderA4Preview);
  if (chkSheetCut) chkSheetCut.addEventListener("change", renderA4Preview);

  const btnPrintRefresh = document.getElementById("btnPrintRefresh");
  if (btnPrintRefresh) btnPrintRefresh.addEventListener("click", refreshPrinters);
  const btnPrintDriver = document.getElementById("btnPrintDriver");
  if (btnPrintDriver) {
    btnPrintDriver.addEventListener("click", async () => {
      const p = printPrinterSel ? printPrinterSel.value : "";
      if (!p) { showToast("Selecione uma impressora."); return; }
      try {
        await window.pywebview.api.photo_open_printer_prefs(p);
      } catch (err) {
        showToast(err.message || String(err));
      }
    });
  }

  async function runPrintOrPdf(savePdfOnly) {
    if (printActiveIds.length === 0) return;
    const opts = {
      printer: printPrinterSel ? printPrinterSel.value : "",
      copies: Math.max(1, Math.min(20, Number(printCopiesInput.value) || 1)),
      quality: printQualitySel ? printQualitySel.value : "high",
      paper: printPaperSel ? printPaperSel.value : "photo",
      total_slots: Math.max(1, Math.min(36, Number(printQtyInput.value) || 6)),
      gap_mm: Number(printGapSel.value) || 0,
      cut_lines: chkSheetCut.checked,
    };
    const btn = savePdfOnly ? document.getElementById("btnPrintSavePdf") : document.getElementById("btnSheetExport");
    const oldText = btn ? btn.textContent : "";
    if (btn) { btn.disabled = true; btn.textContent = savePdfOnly ? "Gerando..." : "Imprimindo..."; }
    try {
      await window.pywebview.api.photo_print_a4(
        printActiveIds,
        opts,
        studioState.dpi,
        savePdfOnly,
        els.studioDest ? els.studioDest.value : ""
      );
      sheetModal.style.display = "none";
      showToast(savePdfOnly ? "PDF A4 gerado em escala real!" : `Enviado para ${opts.printer || "impressora padrão"}!`);
    } catch (err) {
      showToast(`Erro: ${err.message || err}`);
    } finally {
      if (btn) { btn.disabled = false; btn.textContent = oldText; }
    }
  }

  const btnSheetExport = document.getElementById("btnSheetExport");
  if (btnSheetExport) btnSheetExport.addEventListener("click", () => runPrintOrPdf(false));
  const btnPrintSavePdf = document.getElementById("btnPrintSavePdf");
  if (btnPrintSavePdf) btnPrintSavePdf.addEventListener("click", () => runPrintOrPdf(true));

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
