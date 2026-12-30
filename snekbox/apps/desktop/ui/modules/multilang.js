(() => {
  const snekbox = window.SnekBox;
  let mlDatabases = [];
  let mlTables = [];
  let mlSelected = new Set();
  let mlSourceCustom = false;
  const targetPresets = [
    { key: 'en', label: 'en' },
    { key: 'cn', label: 'cn' },
    { key: 'ja', label: 'ja' },
    { key: 'ko', label: 'ko' },
    { key: 'fr', label: 'fr' },
    { key: 'th', label: 'th' }
  ];

  let liveScan = null;
  let scanRevision = 0;
  let pendingPlan = null;
  let configRetry = null;
  let busy = false;

  function selection() {
    return {
      endpoint: liveScan?.endpoint,
      database: document.querySelector('#ml-db-input').value.trim(),
      sourceLang: mlSourceLang(),
      targetLang: mlTargetLang(),
      site: document.querySelector('#ml-site-select').value,
      selectedTables: [...mlSelected].sort()
    };
  }

  function syncExecute() {
    document.querySelector('#ml-execute').disabled = busy || !liveScan || !mlSelected.size || !mlTargetLang();
  }

  function invalidateScan() {
    scanRevision++;
    pendingPlan = null;
    liveScan = null;
    mlTables = [];
    mlSelected.clear();
    renderTables();
    syncExecute();
  }
  function mlSourceLang() {
    return (mlSourceCustom ? document.querySelector('#ml-source-input')?.value : document.querySelector('#ml-source-select')?.value)?.trim().toLowerCase() || 'vi';
  }

  function mlTargetLang() {
    return (document.querySelector('#ml-target-input')?.value || '').trim().toLowerCase();
  }

  function setNotice(msg = '', isError = false) {
    const el = document.querySelector('#ml-notice');
    if (!el) return;
    el.textContent = msg;
    el.hidden = !msg;
    el.classList.toggle('notice--error', Boolean(isError));
  }

  function renderDbMenu(filter = '') {
    const menu = document.querySelector('#ml-db-menu');
    if (!menu) return;
    const q = filter.trim().toLowerCase();
    const list = mlDatabases.filter(d => !q || d.toLowerCase().includes(q));
    if (!list.length) {
      menu.replaceChildren(snekbox.makeEl('div', 'db-combobox__empty', 'Không có CSDL khớp.'));
      return;
    }
    menu.replaceChildren(...list.map(db => {
      const btn = snekbox.makeEl('button', 'db-combobox__item', db);
      btn.type = 'button';
      btn.addEventListener('click', () => {
        document.querySelector('#ml-db-input').value = db;
        menu.hidden = true;
        invalidateScan();
      });
      return btn;
    }));
  }

  function syncChipActive() {
    const cur = mlTargetLang();
    document.querySelectorAll('#ml-target-chips .lang-chip').forEach(btn => {
      btn.classList.toggle('lang-chip--active', btn.dataset.langKey === cur);
    });
  }

  function renderChips() {
    const wrap = document.querySelector('#ml-target-chips');
    if (!wrap) return;
    wrap.replaceChildren(...targetPresets.map(p => {
      const btn = snekbox.makeEl('button', 'lang-chip', p.label);
      btn.type = 'button';
      btn.dataset.langKey = p.key;
      btn.addEventListener('click', () => {
        document.querySelector('#ml-target-input').value = p.key;
        syncChipActive();
        renderPreview();
        syncExecute();
      });
      return btn;
    }));
    syncChipActive();
  }

  function renderPreview() {
    const wrap = document.querySelector('#ml-preview-chips');
    if (!wrap) return;
    const src = mlSourceLang();
    const dst = mlTargetLang() || 'en';
    const samples = [`name${src} → name${dst}`, `slug${src} → slug${dst}`, `desc${src} → desc${dst}`, `content${src} → content${dst}`];
    wrap.replaceChildren(...samples.map(s => snekbox.makeEl('span', 'tag-badge tag-badge--accent', s)));
  }

  function renderTables() {
    const body = document.querySelector('#ml-tables-body');
    const count = document.querySelector('#ml-tables-count');
    const emptyEl = document.querySelector('#ml-tables-empty');
    const wrapEl = document.querySelector('#ml-tables-wrap');
    if (!body) return;
    if (count) count.textContent = `${mlSelected.size}/${mlTables.length}`;
        syncExecute();
    const hasTables = mlTables.length > 0;
    if (emptyEl) emptyEl.hidden = hasTables;
    if (wrapEl) wrapEl.hidden = !hasTables;
    if (!hasTables) {
      body.replaceChildren();
      return;
    }
    body.replaceChildren(...mlTables.map(t => {
      const tr = snekbox.makeEl('tr', 'data-table__row');
      const c1 = snekbox.makeEl('td', 'data-table__cell data-table__column--check');
      const cb = document.createElement('input');
      cb.type = 'checkbox';
      cb.className = 'check-item__input';
      cb.checked = mlSelected.has(t.table);
      cb.addEventListener('change', () => {
        if (cb.checked) mlSelected.add(t.table); else mlSelected.delete(t.table);
        if (count) count.textContent = `${mlSelected.size}/${mlTables.length}`;
      });
      c1.append(cb);
      const c2 = snekbox.makeEl('th', 'data-table__cell', t.table);
      c2.scope = 'row';
      const c3 = snekbox.makeEl('td', 'data-table__cell');
      c3.append(snekbox.makeEl('span', 'tag-badge', t.mode || 'column_duplicate'));
      const c4 = snekbox.makeEl('td', 'data-table__cell', String((t.columns || []).length));
      const c5 = snekbox.makeEl('td', 'data-table__cell', (t.columns || []).slice(0, 4).map(c => c.name || c).join(', '));
      tr.append(c1, c2, c3, c4, c5);
      return tr;
    }));
  }

  async function loadDbs() {
    const res = await window.api.multilangDatabases().catch(err => ({ ok: false, error: err.message }));
    if (!res?.ok) {
      setNotice(res?.error || 'Không tải được danh sách CSDL.', true);
      return;
    }
    mlDatabases = res.data?.databases || [];
    document.querySelector('#ml-endpoint').textContent = `Workspace · ${res.data?.endpoint || 'Chưa kết nối'}`;
    renderDbMenu('');
    const input = document.querySelector('#ml-db-input');
    if (input && !input.value && res.data?.suggested) {
      input.value = res.data.suggested;
    }
  }

  async function scan() {
    invalidateScan();
    const revision = scanRevision;
    const { database, sourceLang } = selection();
    if (!database) { setNotice('Chọn cơ sở dữ liệu để quét.', true); return; }
    setNotice('Đang quét cấu trúc bảng…');
    const res = await window.api.multilangScan({ database, sourceLang });
    if (revision !== scanRevision) return;
    if (!res?.ok) { setNotice(res?.error || 'Quét thất bại.', true); return; }
    const data = res.data;
    mlTables = data.tables || [];
    if (data.source === 'database' && data.endpoint && !data.warning) {
      liveScan = { database, sourceLang, endpoint: data.endpoint };
      mlSelected = new Set(mlTables.map(item => item.table));
    }
    document.querySelector('#ml-endpoint').textContent = `Workspace · ${data.endpoint || 'Chưa kết nối'}`;
    const badge = document.querySelector('#ml-scan-source-badge');
    if (badge) badge.textContent = liveScan ? 'Database' : 'Tham khảo';
    setNotice(data.warning || `Đã phát hiện ${mlTables.length} bảng trên ${database}.`, !liveScan);
    renderTables();
    syncExecute();
  }

  function populateSites() {
    const sel = document.querySelector('#ml-site-select');
    if (!sel) return;
    const prev = sel.value;
    const sites = snekbox.state.current?.sites || [];
    sel.replaceChildren(
      Object.assign(snekbox.makeEl('option', 'field__option', '-- Không đồng bộ --'), { value: '' }),
      ...sites.map(s => Object.assign(snekbox.makeEl('option', 'field__option', `${s.name} (${s.directory})`), { value: s.name }))
    );
    if (prev && [...sel.options].some(o => o.value === prev)) sel.value = prev;
  }

  async function initView() {
    populateSites();
    renderChips();
    renderPreview();
    renderTables();
    if (!mlDatabases.length) await loadDbs();
  }

  function init() {
    document.querySelector('#ml-reload-dbs')?.addEventListener('click', loadDbs);
    document.querySelector('#ml-scan-btn')?.addEventListener('click', scan);
    document.querySelector('#ml-rescan')?.addEventListener('click', scan);
    document.querySelector('#ml-db-toggle')?.addEventListener('click', () => {
      const menu = document.querySelector('#ml-db-menu');
      menu.hidden = !menu.hidden;
      if (!menu.hidden) renderDbMenu(document.querySelector('#ml-db-input').value);
    });
    document.querySelector('#ml-db-input')?.addEventListener('input', e => {
      invalidateScan();
      renderDbMenu(e.target.value);
      document.querySelector('#ml-db-menu').hidden = false;
    });
    document.querySelector('#ml-source-mode-toggle')?.addEventListener('click', () => {
      mlSourceCustom = !mlSourceCustom;
      document.querySelector('#ml-source-select').hidden = mlSourceCustom;
      document.querySelector('#ml-source-input').hidden = !mlSourceCustom;
      invalidateScan();
      document.querySelector('#ml-source-mode-toggle').textContent = mlSourceCustom ? 'Chọn sẵn' : 'Tự nhập';
      renderPreview();
    });
    for (const [selector, event] of [['#ml-source-select', 'change'], ['#ml-source-input', 'input']]) {
      document.querySelector(selector)?.addEventListener(event, () => { invalidateScan(); renderPreview(); });
    }
    document.querySelector('#ml-target-input')?.addEventListener('input', () => {
      syncChipActive();
      renderPreview();
    });
    document.addEventListener('click', event => {
      const box = document.querySelector('#ml-db-combobox');
      const menu = document.querySelector('#ml-db-menu');
      if (box && menu && !menu.hidden && !box.contains(event.target)) {
        menu.hidden = true;
      }
    });
    document.querySelector('#ml-target-input')?.addEventListener('input', syncExecute);
    document.querySelector('#ml-select-all')?.addEventListener('click', () => {
      if (liveScan) mlSelected = new Set(mlTables.map(item => item.table));
      renderTables();
      syncExecute();
    });
    document.querySelector('#ml-deselect-all')?.addEventListener('click', () => {
      mlSelected.clear();
      renderTables();
      syncExecute();
    });

    const dialog = document.querySelector('#ml-confirm-dialog');
    const retry = document.querySelector('#ml-retry-config');
    const status = document.querySelector('#ml-result-summary');
    let dbSummary = '';
    async function syncConfig() {
      if (!configRetry || retry.disabled) return;
      retry.disabled = true;
      try {
        const response = await window.api.multilangSyncConfig(configRetry);
        if (!response?.ok) {
          status.textContent = `${dbSummary} · Lỗi cấu hình`;
          setNotice(response?.error || 'Không đồng bộ được cấu hình.', true);
          retry.hidden = false;
          return;
        }
        status.textContent = `${dbSummary} · ${response.data?.updated ? 'Đã cập nhật cấu hình' : response.data?.reason || 'Cấu hình đã có ngôn ngữ'}`;
        configRetry = null;
        retry.hidden = true;
        setNotice();
      } finally {
        retry.disabled = false;
      }
    }
    retry?.addEventListener('click', syncConfig);

    document.querySelector('#ml-execute')?.addEventListener('click', async () => {
      if (!liveScan || busy) return;
      const inputs = selection();
      if (inputs.database !== liveScan.database || inputs.sourceLang !== liveScan.sourceLang) {
        invalidateScan();
        return;
      }
      busy = true;
      syncExecute();
      try {
        const plan = await snekbox.invokeData(() => window.api.multilangPreview(inputs));
        if (!plan || JSON.stringify(inputs) !== JSON.stringify(selection())) return;
        pendingPlan = { inputs, plan };
        const details = plan.details.map(item => `${item.table} (${item.columns ? `+${item.columns} cột` : item.rows ? `+${item.rows} dòng` : 'bỏ qua'})`);
        document.querySelector('#ml-confirm-desc').textContent =
          `${plan.database} tại ${plan.endpoint} · ${plan.sourceLang} → ${plan.targetLang}. ${details.join(', ')}. ${plan.config || 'Giữ nguyên cấu hình dự án.'}`;
        dialog.showModal();
      } finally {
        busy = false;
        syncExecute();
      }
    });
    document.querySelector('#ml-confirm-cancel')?.addEventListener('click', () => dialog.close());
    document.querySelector('#ml-confirm-abort')?.addEventListener('click', () => dialog.close());
    document.querySelector('#ml-confirm-form')?.addEventListener('submit', async event => {
      event.preventDefault();
      dialog.close();
      if (!pendingPlan || busy) return;
      const { inputs, plan } = pendingPlan;
      pendingPlan = null;
      if (JSON.stringify(inputs) !== JSON.stringify(selection())) return;
      invalidateScan();
      busy = true;
      configRetry = null;
      retry.hidden = true;
      document.querySelector('#ml-result-panel').hidden = true;
      try {
        const result = await snekbox.invokeData(() => window.api.multilangExecute({ ...inputs, preview: plan }));
        if (!result) return;
        document.querySelector('#ml-result-panel').hidden = false;
        dbSummary = `${result.tablesProcessed || 0} bảng · +${result.columnsCreated || 0} cột · +${result.rowsUpdated || 0} dòng`;
        status.textContent = dbSummary;
        document.querySelector('#ml-result-log').textContent = [
          ...(result.logs || []), result.safetyBackup && `Bản sao trước khi ghi: ${result.safetyBackup}`
        ].filter(Boolean).join('\n');
        if (plan.site) {
          configRetry = { ...inputs, config: plan.config };
          await syncConfig();
        }
      } finally {
        busy = false;
        syncExecute();
      }
    });
  }

  snekbox.modules.multilang = { init, initView };
})();
