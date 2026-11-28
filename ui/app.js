(() => {
  const params = new URLSearchParams(window.location.search);
  const TOKEN = params.get("token") || "";
  const IS_QUICKLOOK = params.get("mode") === "quicklook";

  const state = {
    tabs: [],
    activeId: null,
    menuInstalled: false,
    quicklookEnabled: true,
    ffmpegFound: false,
    ffmpegPath: "",
    selectedIndex: -1,
    spaceHoldTimer: null,
    innerQlOpenByHold: false,
  };

  const els = {
    topbar: document.getElementById("topbar"),
    tabsStrip: document.getElementById("tabs-strip"),
    filebar: document.getElementById("filebar"),
    fileName: document.getElementById("file-name"),
    fileMeta: document.getElementById("file-meta"),
    modeSwitch: document.getElementById("mode-switch"),
    btnSave: document.getElementById("btn-save"),
    btnPrint: document.getElementById("btn-print"),
    btnConvert: document.getElementById("btn-convert"),
    convertMenu: document.getElementById("convert-menu"),
    btnReveal: document.getElementById("btn-reveal"),
    quicklookBar: document.getElementById("quicklook-bar"),
    qlName: document.getElementById("ql-name"),
    qlMeta: document.getElementById("ql-meta"),
    emptyState: document.getElementById("empty-state"),
    viewer: document.getElementById("viewer"),
    dropOverlay: document.getElementById("drop-overlay"),
    settingsModal: document.getElementById("settings-modal"),
    btnToggleMenu: document.getElementById("btn-toggle-menu"),
    btnToggleQuicklook: document.getElementById("btn-toggle-quicklook"),
    btnToggleAutostart: document.getElementById("btn-toggle-autostart"),
    btnTogglePath: document.getElementById("btn-toggle-path"),
    themeSelect: document.getElementById("theme-select"),
    ffmpegStatus: document.getElementById("ffmpeg-status"),
    innerQlModal: document.getElementById("inner-ql-modal"),
    innerQlTitle: document.getElementById("inner-ql-title"),
    innerQlBody: document.getElementById("inner-ql-body"),
    toast: document.getElementById("toast"),
  };

  function postIpc(action, payload = {}) {
    if (window.ipc && typeof window.ipc.postMessage === "function") {
      window.ipc.postMessage(JSON.stringify({ action, ...payload }));
    }
  }

  function rawUrl(filePath) {
    return `/raw?token=${encodeURIComponent(TOKEN)}&path=${encodeURIComponent(filePath)}`;
  }

  function transcodeUrl(filePath) {
    return `/transcode?token=${encodeURIComponent(TOKEN)}&path=${encodeURIComponent(filePath)}`;
  }

  function zipEntryUrl(archivePath, entry) {
    return `/zip-entry?token=${encodeURIComponent(TOKEN)}&path=${encodeURIComponent(archivePath)}&entry=${encodeURIComponent(entry)}`;
  }

  let toastTimer = null;
  function showToast(msg, ms = 3200) {
    els.toast.textContent = msg;
    els.toast.classList.remove("hidden");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => els.toast.classList.add("hidden"), ms);
  }

  function applyTheme(val) {
    localStorage.setItem("unifile-theme", val);
    if (val === "system") {
      document.documentElement.removeAttribute("data-theme");
    } else {
      document.documentElement.setAttribute("data-theme", val);
    }
    els.themeSelect.value = val;
  }

  function initTheme() {
    const saved = localStorage.getItem("unifile-theme") || "system";
    applyTheme(saved);
  }

  if (IS_QUICKLOOK) {
    els.topbar.classList.add("hidden");
    els.filebar.classList.add("hidden");
    els.emptyState.classList.add("hidden");
    els.quicklookBar.classList.remove("hidden");
  }

  function getActiveTab() {
    return state.tabs.find((t) => t.id === state.activeId) || null;
  }

  function openPayloadInTab(payload) {
    const existing = state.tabs.find((t) => t.payload.path === payload.path);
    if (existing) {
      existing.payload = payload;
      existing.dirty = false;
      existing.draftText = payload.text ?? "";
      existing.draftSheets = payload.sheets ? structuredClone(payload.sheets) : null;
      state.activeId = existing.id;
    } else {
      const id = `${Date.now()}_${Math.random().toString(36).slice(2, 7)}`;
      const defaultMode =
        payload.category === "text" || payload.category === "code" ? "edit" : "preview";
      state.tabs.push({
        id,
        payload,
        mode: defaultMode,
        dirty: false,
        draftText: payload.text ?? "",
        draftSheets: payload.sheets ? structuredClone(payload.sheets) : null,
        activeSheet: 0,
        sheetFilter: "",
        imgZoom: 1,
        imgRotate: 0,
        imgChecker: false,
      });
      state.activeId = id;
    }
    state.selectedIndex = -1;
    renderAll();
  }

  function closeTab(id) {
    const idx = state.tabs.findIndex((t) => t.id === id);
    if (idx === -1) return;
    state.tabs.splice(idx, 1);
    if (state.activeId === id) {
      const next = state.tabs[idx] || state.tabs[idx - 1] || null;
      state.activeId = next ? next.id : null;
    }
    renderAll();
  }

  function renderTabs() {
    els.tabsStrip.innerHTML = "";
    for (const tab of state.tabs) {
      const btn = document.createElement("div");
      btn.className = "tab-item" + (tab.id === state.activeId ? " active" : "");
      btn.title = tab.payload.path;

      const label = document.createElement("span");
      label.className = "tab-label";
      label.textContent = tab.payload.name;
      btn.appendChild(label);

      if (tab.dirty) {
        const dot = document.createElement("span");
        dot.className = "tab-dirty";
        btn.appendChild(dot);
      }

      const close = document.createElement("span");
      close.className = "tab-close";
      close.textContent = "×";
      close.addEventListener("click", (e) => {
        e.stopPropagation();
        closeTab(tab.id);
      });
      btn.appendChild(close);

      btn.addEventListener("click", () => {
        state.activeId = tab.id;
        state.selectedIndex = -1;
        renderAll();
      });

      els.tabsStrip.appendChild(btn);
    }
  }

  function renderAll() {
    if (IS_QUICKLOOK) return;
    renderTabs();
    const tab = getActiveTab();
    if (!tab) {
      els.filebar.classList.add("hidden");
      els.viewer.classList.add("hidden");
      els.emptyState.classList.remove("hidden");
      els.viewer.innerHTML = "";
      return;
    }

    els.emptyState.classList.add("hidden");
    els.filebar.classList.remove("hidden");
    els.viewer.classList.remove("hidden");

    const p = tab.payload;
    els.fileName.textContent = p.name;
    const extLabel = p.ext ? p.ext.toUpperCase() : p.category.toUpperCase();
    let meta = `${extLabel} · ${p.size_human}`;
    if (p.image_width && p.image_height) {
      meta += ` · ${p.image_width}×${p.image_height}`;
    }
    els.fileMeta.textContent = meta;

    const hasPreviewAndEdit =
      p.category === "markdown" || p.category === "code" && p.ext === "svg";
    els.modeSwitch.classList.toggle("hidden", !hasPreviewAndEdit);
    if (hasPreviewAndEdit) {
      els.modeSwitch.querySelectorAll(".seg-btn").forEach((b) => {
        b.classList.toggle("active", b.dataset.mode === tab.mode);
      });
    }

    const canSave = p.editable;
    els.btnSave.classList.toggle("hidden", !canSave);
    els.btnSave.textContent = tab.dirty ? "Сохранить *" : "Сохранить";

    const canPrint = ["markdown", "docx", "doc", "epub", "fb2", "rtf", "spreadsheet"].includes(p.category);
    els.btnPrint.classList.toggle("hidden", !canPrint);

    buildConvertMenu(p);
    renderViewer(els.viewer, p, tab, false);
  }

  function buildConvertMenu(p) {
    els.convertMenu.innerHTML = "";
    const labels = {
      mp3: "Аудио MP3",
      wav: "Аудио WAV",
      flac: "Аудио FLAC",
      ogg: "Аудио OGG",
      m4a: "Аудио M4A",
      aac: "Аудио AAC",
      mp4: "Видео MP4",
      webm: "Видео WebM",
      gif: "Анимация GIF",
      webp: "Изображение WebP",
      png: "Картинка PNG",
      jpg: "Картинка JPG",
      bmp: "Картинка BMP",
      ico: "Иконка ICO",
      tiff: "Картинка TIFF",
      xlsx: "Таблица XLSX",
      csv: "Таблица CSV",
      tsv: "Таблица TSV",
      json: "Данные JSON",
      html: "Страница HTML",
      md: "Документ Markdown",
      txt: "Текст TXT",
      zip: "Архив ZIP",
      "tar.gz": "Архив TAR.GZ",
      extract: "Распаковать в папку",
    };

    for (const target of p.supported_conversions || []) {
      const btn = document.createElement("button");
      btn.className = "menu-item";
      const left = document.createElement("span");
      left.textContent = labels[target] || target.toUpperCase();
      const right = document.createElement("span");
      right.className = "menu-ext";
      right.textContent = target === "extract" ? "папка" : `.${target}`;
      btn.append(left, right);
      btn.addEventListener("click", () => {
        els.convertMenu.classList.add("hidden");
        showToast(`Конвертация в ${target.toUpperCase()}...`, 15000);
        postIpc("convert", { path: p.path, target });
      });
      els.convertMenu.appendChild(btn);
    }
  }

  function renderViewer(container, p, tab, isQuickLook) {
    container.innerHTML = "";

    if (p.category === "text" || p.category === "code" || p.category === "markdown") {
      if (!isQuickLook && (tab.mode === "edit" || (p.category !== "markdown" && !(p.ext === "svg" && tab.mode === "preview")))) {
        renderTextEditor(container, p, tab);
      } else if (p.category === "markdown") {
        const scroll = document.createElement("div");
        scroll.className = "doc-scroll";
        const art = document.createElement("article");
        art.className = "doc-article";
        art.innerHTML = p.html || "";
        scroll.appendChild(art);
        container.appendChild(scroll);
      } else if (p.ext === "svg") {
        const stage = document.createElement("div");
        stage.className = "image-canvas checker";
        const img = document.createElement("img");
        img.className = "preview-img";
        img.src = rawUrl(p.path);
        stage.appendChild(img);
        container.appendChild(stage);
      } else {
        const pre = document.createElement("pre");
        pre.className = "hex-pre";
        pre.textContent = p.text || "";
        container.appendChild(pre);
      }
      return;
    }

    if (p.category === "spreadsheet") {
      renderSpreadsheet(container, p, tab, isQuickLook);
      return;
    }

    if (["docx", "doc", "epub", "fb2", "rtf"].includes(p.category)) {
      const scroll = document.createElement("div");
      scroll.className = "doc-scroll";
      const art = document.createElement("article");
      art.className = "doc-article";
      art.innerHTML = p.html || "";
      art.querySelectorAll("img[data-zip-entry]").forEach((img) => {
        const entry = img.getAttribute("data-zip-entry");
        if (entry) img.src = zipEntryUrl(p.path, entry);
      });
      scroll.appendChild(art);
      container.appendChild(scroll);
      return;
    }

    if (p.category === "pdf") {
      const frame = document.createElement("iframe");
      frame.className = "pdf-frame";
      frame.src = rawUrl(p.path);
      container.appendChild(frame);
      return;
    }

    if (p.category === "image") {
      renderImageViewer(container, p, tab, isQuickLook);
      return;
    }

    if (p.category === "video") {
      const stage = document.createElement("div");
      stage.className = "media-stage";
      const video = document.createElement("video");
      video.className = "media-video";
      video.controls = true;
      video.autoplay = true;
      video.src = p.needs_transcode ? transcodeUrl(p.path) : rawUrl(p.path);
      video.addEventListener("error", () => {
        if (!video.dataset.fallback) {
          video.dataset.fallback = "1";
          video.src = transcodeUrl(p.path);
        }
      });
      stage.appendChild(video);
      if (p.needs_transcode) {
        const note = document.createElement("div");
        note.className = "file-meta-text";
        note.textContent = "Потоковое декодирование через FFmpeg";
        stage.appendChild(note);
      }
      container.appendChild(stage);
      return;
    }

    if (p.category === "audio") {
      const stage = document.createElement("div");
      stage.className = "media-stage";
      const card = document.createElement("div");
      card.className = "media-audio-card";
      const title = document.createElement("div");
      title.className = "file-name";
      title.textContent = p.name;
      const audio = document.createElement("audio");
      audio.className = "media-audio";
      audio.controls = true;
      audio.autoplay = true;
      audio.src = rawUrl(p.path);
      card.append(title, audio);
      stage.appendChild(card);
      container.appendChild(stage);
      return;
    }

    if (p.category === "archive") {
      renderArchiveViewer(container, p, isQuickLook);
      return;
    }

    if (p.category === "folder") {
      renderFolderViewer(container, p, isQuickLook);
      return;
    }

    const pre = document.createElement("pre");
    pre.className = "hex-pre";
    pre.textContent = p.hex_preview || "Пустой бинарный файл";
    container.appendChild(pre);
  }

  function renderTextEditor(container, p, tab) {
    const wrap = document.createElement("div");
    wrap.className = "editor-wrap";

    const ta = document.createElement("textarea");
    ta.className = "code-textarea";
    ta.spellcheck = false;
    ta.value = tab.draftText;
    ta.readOnly = !p.editable;

    const status = document.createElement("div");
    status.className = "editor-status";
    const updateStatus = () => {
      const lines = ta.value.split("\n").length;
      const chars = ta.value.length;
      status.textContent = `${lines} строк · ${chars} символов${p.note ? " · " + p.note : ""}`;
    };
    updateStatus();

    ta.addEventListener("input", () => {
      tab.draftText = ta.value;
      if (!tab.dirty) {
        tab.dirty = true;
        renderTabs();
        els.btnSave.textContent = "Сохранить *";
      }
      updateStatus();
    });

    ta.addEventListener("keydown", (e) => {
      if (e.key === "Tab") {
        e.preventDefault();
        const start = ta.selectionStart;
        const end = ta.selectionEnd;
        ta.value = ta.value.slice(0, start) + "  " + ta.value.slice(end);
        ta.selectionStart = ta.selectionEnd = start + 2;
        tab.draftText = ta.value;
        tab.dirty = true;
      }
    });

    wrap.append(ta, status);
    container.appendChild(wrap);
  }

  function renderSpreadsheet(container, p, tab, isQuickLook) {
    const sheets = (tab && tab.draftSheets) || p.sheets || [];
    const activeIdx = tab ? tab.activeSheet : 0;
    const current = sheets[activeIdx] || { name: "Sheet1", rows: [] };

    const wrap = document.createElement("div");
    wrap.className = "sheet-wrap";

    const bar = document.createElement("div");
    bar.className = "sheet-toolbar";

    const tabsEl = document.createElement("div");
    tabsEl.className = "sheet-tabs";
    sheets.forEach((s, idx) => {
      const b = document.createElement("button");
      b.className = "btn btn-sm" + (idx === activeIdx ? " btn-primary" : "");
      b.textContent = s.name;
      b.addEventListener("click", () => {
        if (tab) {
          tab.activeSheet = idx;
          renderViewer(container, p, tab, isQuickLook);
        }
      });
      tabsEl.appendChild(b);
    });

    const rightBox = document.createElement("div");
    rightBox.style.display = "flex";
    rightBox.style.gap = "6px";

    if (!isQuickLook && tab) {
      const addRowBtn = document.createElement("button");
      addRowBtn.className = "btn btn-sm";
      addRowBtn.textContent = "+ Строка";
      addRowBtn.addEventListener("click", () => {
        const cols = Math.max(1, current.rows[0]?.length || 3);
        current.rows.push(new Array(cols).fill(""));
        tab.dirty = true;
        renderAll();
      });
      rightBox.appendChild(addRowBtn);

      const search = document.createElement("input");
      search.className = "sheet-search";
      search.placeholder = "Фильтр по таблице...";
      search.value = tab.sheetFilter || "";
      search.addEventListener("input", () => {
        tab.sheetFilter = search.value;
        renderGridBody();
      });
      rightBox.appendChild(search);
    }

    bar.append(tabsEl, rightBox);
    wrap.appendChild(bar);

    const scroll = document.createElement("div");
    scroll.className = "grid-scroll";
    const table = document.createElement("table");
    table.className = "data-grid";
    const tbody = document.createElement("tbody");

    function renderGridBody() {
      tbody.innerHTML = "";
      const filter = ((tab && tab.sheetFilter) || "").trim().toLowerCase();
      const maxCols = current.rows.reduce((m, r) => Math.max(m, r.length), 1);

      const headTr = document.createElement("tr");
      const corner = document.createElement("th");
      corner.textContent = "#";
      headTr.appendChild(corner);
      for (let c = 0; c < maxCols; c++) {
        const th = document.createElement("th");
        th.textContent = colName(c);
        headTr.appendChild(th);
      }
      tbody.appendChild(headTr);

      current.rows.forEach((row, rIdx) => {
        if (filter && !row.some((cell) => String(cell).toLowerCase().includes(filter))) {
          return;
        }
        const tr = document.createElement("tr");
        const numTd = document.createElement("td");
        numTd.className = "row-num";
        numTd.textContent = String(rIdx + 1);
        tr.appendChild(numTd);

        for (let c = 0; c < maxCols; c++) {
          const td = document.createElement("td");
          td.textContent = row[c] ?? "";
          if (!isQuickLook && p.editable) {
            td.contentEditable = "true";
            td.addEventListener("input", () => {
              while (row.length <= c) row.push("");
              row[c] = td.textContent;
              if (tab && !tab.dirty) {
                tab.dirty = true;
                renderTabs();
                els.btnSave.textContent = "Сохранить *";
              }
            });
          }
          tr.appendChild(td);
        }
        tbody.appendChild(tr);
      });
    }

    renderGridBody();
    table.appendChild(tbody);
    scroll.appendChild(table);
    wrap.appendChild(scroll);
    container.appendChild(wrap);
  }

  function colName(idx) {
    let s = "";
    let n = idx;
    while (true) {
      s = String.fromCharCode(65 + (n % 26)) + s;
      if (n < 26) break;
      n = Math.floor(n / 26) - 1;
    }
    return s;
  }

  function renderImageViewer(container, p, tab, isQuickLook) {
    const stage = document.createElement("div");
    stage.className = "image-stage";

    let zoom = tab ? tab.imgZoom : 1;
    let rotate = tab ? tab.imgRotate : 0;
    let checker = tab ? tab.imgChecker : false;

    const canvas = document.createElement("div");
    canvas.className = "image-canvas" + (checker ? " checker" : "");
    const img = document.createElement("img");
    img.className = "preview-img";
    img.src = rawUrl(p.path);

    const applyTransform = () => {
      img.style.transform = `scale(${zoom}) rotate(${rotate}deg)`;
    };

    if (!isQuickLook) {
      const bar = document.createElement("div");
      bar.className = "image-toolbar";

      const btnOut = document.createElement("button");
      btnOut.className = "btn btn-sm";
      btnOut.textContent = "−";
      btnOut.onclick = () => {
        zoom = Math.max(0.1, +(zoom - 0.2).toFixed(2));
        if (tab) tab.imgZoom = zoom;
        applyTransform();
      };

      const btnReset = document.createElement("button");
      btnReset.className = "btn btn-sm";
      btnReset.textContent = "100%";
      btnReset.onclick = () => {
        zoom = 1;
        rotate = 0;
        if (tab) {
          tab.imgZoom = 1;
          tab.imgRotate = 0;
        }
        applyTransform();
      };

      const btnIn = document.createElement("button");
      btnIn.className = "btn btn-sm";
      btnIn.textContent = "+";
      btnIn.onclick = () => {
        zoom = Math.min(8, +(zoom + 0.2).toFixed(2));
        if (tab) tab.imgZoom = zoom;
        applyTransform();
      };

      const btnRot = document.createElement("button");
      btnRot.className = "btn btn-sm";
      btnRot.textContent = "Повернуть 90°";
      btnRot.onclick = () => {
        rotate = (rotate + 90) % 360;
        if (tab) tab.imgRotate = rotate;
        applyTransform();
      };

      const btnGrid = document.createElement("button");
      btnGrid.className = "btn btn-sm";
      btnGrid.textContent = "Сетка прозрачности";
      btnGrid.onclick = () => {
        checker = !checker;
        if (tab) tab.imgChecker = checker;
        canvas.classList.toggle("checker", checker);
      };

      bar.append(btnOut, btnReset, btnIn, btnRot, btnGrid);
      stage.appendChild(bar);
    }

    canvas.addEventListener("wheel", (e) => {
      e.preventDefault();
      zoom = Math.min(8, Math.max(0.1, +(zoom + (e.deltaY < 0 ? 0.15 : -0.15)).toFixed(2)));
      if (tab) tab.imgZoom = zoom;
      applyTransform();
    });

    applyTransform();
    canvas.appendChild(img);
    stage.appendChild(canvas);
    container.appendChild(stage);
  }

  function renderArchiveViewer(container, p, isQuickLook) {
    const wrap = document.createElement("div");
    wrap.className = "list-wrap";

    if (!isQuickLook) {
      const bar = document.createElement("div");
      bar.className = "sheet-toolbar";
      const info = document.createElement("span");
      info.className = "file-meta-text";
      info.textContent = `Элементов: ${(p.archive_entries || []).length} (нажмите Пробел или клик для просмотра)`;
      const extBtn = document.createElement("button");
      extBtn.className = "btn btn-sm btn-primary";
      extBtn.textContent = "Распаковать всё рядом";
      extBtn.onclick = () => {
        showToast("Распаковка архива...", 10000);
        postIpc("convert", { path: p.path, target: "extract" });
      };
      bar.append(info, extBtn);
      wrap.appendChild(bar);
    }

    const scroll = document.createElement("div");
    scroll.className = "grid-scroll";
    const table = document.createElement("table");
    table.className = "list-table";
    table.innerHTML = "<thead><tr><th>Имя</th><th>Размер</th><th>Сжатый</th></tr></thead>";
    const tbody = document.createElement("tbody");

    (p.archive_entries || []).forEach((entry, idx) => {
      const tr = document.createElement("tr");
      tr.className = "list-row";
      tr.dataset.idx = String(idx);
      tr.innerHTML = `<td>${escapeHtml(entry.name)}</td><td>${entry.is_dir ? "Папка" : formatBytes(entry.size)}</td><td>${entry.is_dir ? "—" : formatBytes(entry.compressed_size)}</td>`;
      if (!isQuickLook) {
        tr.addEventListener("click", () => {
          selectRow(tbody, idx);
          if (entry.previewable) {
            openArchiveEntryPreview(p.path, entry.name);
          }
        });
      }
      tbody.appendChild(tr);
    });

    table.appendChild(tbody);
    scroll.appendChild(table);
    wrap.appendChild(scroll);
    container.appendChild(wrap);
  }

  function renderFolderViewer(container, p, isQuickLook) {
    const wrap = document.createElement("div");
    wrap.className = "list-wrap";

    if (!isQuickLook) {
      const bar = document.createElement("div");
      bar.className = "sheet-toolbar";
      const info = document.createElement("span");
      info.className = "file-meta-text";
      info.textContent = `Файлов и папок: ${(p.folder_entries || []).length} (клик — открыть, Пробел — быстрый просмотр)`;
      bar.appendChild(info);
      wrap.appendChild(bar);
    }

    const scroll = document.createElement("div");
    scroll.className = "grid-scroll";
    const table = document.createElement("table");
    table.className = "list-table";
    table.innerHTML = "<thead><tr><th>Имя</th><th>Размер</th></tr></thead>";
    const tbody = document.createElement("tbody");

    (p.folder_entries || []).forEach((entry, idx) => {
      const tr = document.createElement("tr");
      tr.className = "list-row";
      tr.dataset.idx = String(idx);
      tr.innerHTML = `<td>${escapeHtml(entry.name)}</td><td>${escapeHtml(entry.size_human)}</td>`;
      if (!isQuickLook) {
        tr.addEventListener("click", () => selectRow(tbody, idx));
        tr.addEventListener("dblclick", () => postIpc("open_path", { path: entry.path }));
      }
      tbody.appendChild(tr);
    });

    table.appendChild(tbody);
    scroll.appendChild(table);
    wrap.appendChild(scroll);
    container.appendChild(wrap);
  }

  function selectRow(tbody, idx) {
    state.selectedIndex = idx;
    tbody.querySelectorAll("tr").forEach((r, i) => {
      r.classList.toggle("selected", i === idx);
    });
  }

  function openArchiveEntryPreview(archivePath, entryName) {
    const ext = entryName.split(".").pop().toLowerCase();
    els.innerQlTitle.textContent = entryName;
    els.innerQlBody.innerHTML = "";
    if (["png", "jpg", "jpeg", "webp", "gif", "bmp", "ico", "svg"].includes(ext)) {
      const canvas = document.createElement("div");
      canvas.className = "image-canvas checker";
      const img = document.createElement("img");
      img.className = "preview-img";
      img.src = zipEntryUrl(archivePath, entryName);
      canvas.appendChild(img);
      els.innerQlBody.appendChild(canvas);
      els.innerQlModal.classList.remove("hidden");
    } else {
      fetch(zipEntryUrl(archivePath, entryName))
        .then((r) => r.text())
        .then((txt) => {
          const pre = document.createElement("pre");
          pre.className = "hex-pre";
          pre.textContent = txt;
          els.innerQlBody.appendChild(pre);
          els.innerQlModal.classList.remove("hidden");
        })
        .catch(() => showToast("Не удалось прочитать файл из архива"));
    }
  }

  function escapeHtml(s) {
    return String(s)
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;");
  }

  function formatBytes(b) {
    const u = ["Б", "КБ", "МБ", "ГБ"];
    let v = b;
    let i = 0;
    while (v >= 1024 && i < u.length - 1) {
      v /= 1024;
      i++;
    }
    return i === 0 ? `${v} Б` : `${v.toFixed(1)} ${u[i]}`;
  }

  // Events
  document.getElementById("btn-open").addEventListener("click", () => postIpc("open_file_dialog"));
  document.getElementById("btn-empty-open").addEventListener("click", () => postIpc("open_file_dialog"));
  document.getElementById("btn-empty-folder").addEventListener("click", () => postIpc("open_folder_dialog"));

  document.getElementById("btn-settings").addEventListener("click", () => {
    els.settingsModal.classList.remove("hidden");
  });
  document.getElementById("btn-close-settings").addEventListener("click", () => {
    els.settingsModal.classList.add("hidden");
  });
  document.getElementById("btn-close-inner-ql").addEventListener("click", () => {
    els.innerQlModal.classList.add("hidden");
    els.innerQlBody.innerHTML = "";
  });

  els.btnToggleMenu.addEventListener("click", () => postIpc("toggle_context_menu"));
  els.btnToggleQuicklook.addEventListener("click", () => postIpc("toggle_quicklook"));
  els.btnToggleAutostart.addEventListener("click", () => postIpc("toggle_autostart"));
  els.btnTogglePath.addEventListener("click", () => postIpc("toggle_path"));
  els.themeSelect.addEventListener("change", () => applyTheme(els.themeSelect.value));

  els.btnSave.addEventListener("click", saveActiveTab);
  els.btnPrint.addEventListener("click", () => window.print());
  els.btnReveal.addEventListener("click", () => {
    const tab = getActiveTab();
    if (tab) postIpc("reveal", { path: tab.payload.path });
  });

  els.btnConvert.addEventListener("click", (e) => {
    e.stopPropagation();
    els.convertMenu.classList.toggle("hidden");
  });
  document.addEventListener("click", () => els.convertMenu.classList.add("hidden"));

  els.modeSwitch.querySelectorAll(".seg-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      const tab = getActiveTab();
      if (!tab) return;
      tab.mode = btn.dataset.mode;
      renderAll();
    });
  });

  function saveActiveTab() {
    const tab = getActiveTab();
    if (!tab || !tab.payload.editable) return;
    if (tab.payload.category === "spreadsheet") {
      postIpc("save_table", { path: tab.payload.path, sheets: tab.draftSheets });
    } else {
      postIpc("save_text", { path: tab.payload.path, content: tab.draftText });
    }
  }

  // Keyboard shortcuts + Space QuickLook inside folder/archive views
  window.addEventListener("keydown", (e) => {
    if (IS_QUICKLOOK) return;
    if (e.ctrlKey && e.key.toLowerCase() === "o") {
      e.preventDefault();
      postIpc("open_file_dialog");
      return;
    }
    if (e.ctrlKey && e.key.toLowerCase() === "s") {
      e.preventDefault();
      saveActiveTab();
      return;
    }
    if (e.ctrlKey && e.key.toLowerCase() === "w") {
      e.preventDefault();
      if (state.activeId) closeTab(state.activeId);
      return;
    }

    const activeEl = document.activeElement;
    if (activeEl && (activeEl.tagName === "TEXTAREA" || activeEl.tagName === "INPUT" || activeEl.isContentEditable)) {
      return;
    }

    const tab = getActiveTab();
    if (!tab) return;
    if (tab.payload.category !== "folder" && tab.payload.category !== "archive") return;

    const list = tab.payload.folder_entries || tab.payload.archive_entries || [];
    const tbody = els.viewer.querySelector(".list-table tbody");
    if (!tbody || list.length === 0) return;

    if (e.key === "ArrowDown") {
      e.preventDefault();
      const next = Math.min(list.length - 1, state.selectedIndex + 1);
      selectRow(tbody, next);
      tbody.children[next]?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      const prev = Math.max(0, state.selectedIndex - 1);
      selectRow(tbody, prev);
      tbody.children[prev]?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter" && state.selectedIndex >= 0 && tab.payload.category === "folder") {
      e.preventDefault();
      postIpc("open_path", { path: list[state.selectedIndex].path });
    } else if (e.code === "Space" && !e.repeat && state.selectedIndex >= 0) {
      e.preventDefault();
      const item = list[state.selectedIndex];
      if (!els.innerQlModal.classList.contains("hidden")) {
        els.innerQlModal.classList.add("hidden");
        els.innerQlBody.innerHTML = "";
        return;
      }
      state.innerQlOpenByHold = false;
      state.spaceHoldTimer = setTimeout(() => {
        state.innerQlOpenByHold = true;
      }, 180);

      if (tab.payload.category === "folder") {
        postIpc("preview_inner_file", { path: item.path });
      } else if (item.previewable) {
        openArchiveEntryPreview(tab.payload.path, item.name);
      }
    }
  });

  window.addEventListener("keyup", (e) => {
    if (e.code === "Space") {
      clearTimeout(state.spaceHoldTimer);
      if (state.innerQlOpenByHold) {
        state.innerQlOpenByHold = false;
        els.innerQlModal.classList.add("hidden");
        els.innerQlBody.innerHTML = "";
      }
    }
  });

  // Rust -> JS bridge
  window.__unifile = {
    onFileLoaded(payload) {
      openPayloadInTab(payload);
    },
    onInnerPreviewLoaded(payload) {
      els.innerQlTitle.textContent = payload.name;
      els.innerQlBody.innerHTML = "";
      renderViewer(els.innerQlBody, payload, null, true);
      els.innerQlModal.classList.remove("hidden");
    },
    onSaved(path) {
      const tab = state.tabs.find((t) => t.payload.path === path);
      if (tab) {
        tab.dirty = false;
        tab.payload.text = tab.draftText;
        renderTabs();
        els.btnSave.textContent = "Сохранить";
      }
      showToast("Файл сохранён");
    },
    onConverted(outPath) {
      showToast(`Готово: ${outPath}`, 4500);
    },
    onError(msg) {
      showToast(msg, 4500);
    },
    onDragState(active) {
      els.dropOverlay.classList.toggle("hidden", !active);
    },
    onStatus(status) {
      state.menuInstalled = !!status.menu_installed;
      state.quicklookEnabled = !!status.quicklook_enabled;
      state.ffmpegFound = !!status.ffmpeg_found;
      state.ffmpegPath = status.ffmpeg_path || "";

      els.btnToggleMenu.textContent = state.menuInstalled ? "Отключить" : "Включить";
      els.btnToggleQuicklook.textContent = state.quicklookEnabled ? "Включено" : "Выключено";
      els.btnToggleAutostart.textContent = status.autostart_installed ? "Отключить" : "Включить";
      els.btnTogglePath.textContent = status.path_installed ? "Убрать" : "Добавить";
      els.ffmpegStatus.textContent = state.ffmpegFound
        ? `Найден: ${state.ffmpegPath}`
        : "Не найден (положите ffmpeg.exe рядом с unifile.exe для конвертации видео/аудио)";
    },
    onQuickLookLoad(payload) {
      this.onQuickLookClear();
      els.qlName.textContent = payload.name;
      const extLabel = payload.ext ? payload.ext.toUpperCase() : payload.category.toUpperCase();
      els.qlMeta.textContent = `${extLabel} · ${payload.size_human}`;
      els.viewer.classList.remove("hidden");
      renderViewer(els.viewer, payload, null, true);
    },
    onQuickLookClear() {
      els.viewer.querySelectorAll("video, audio").forEach((m) => {
        m.pause();
        m.removeAttribute("src");
        m.load();
      });
      els.viewer.innerHTML = "";
    },
  };

  initTheme();
  postIpc("ready", { quicklook: IS_QUICKLOOK });
})();
