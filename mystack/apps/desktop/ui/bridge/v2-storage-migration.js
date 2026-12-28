(() => {
  const mystack = window.MyStack;
  if (!mystack || !window.api) return;

  let activeCleanupPlanId = '';
  let migrationBusy = false;

  const el = (tag, cls, text) => {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined && text !== null) node.textContent = String(text);
    return node;
  };

  function injectDashboardBanner() {
    const dash = document.querySelector('#view-dashboard');
    if (!dash || document.querySelector('#v2-ws-banner')) return;
    const banner = el('div', 'notice v2-ws-banner');
    banner.id = 'v2-ws-banner';
    banner.hidden = true;
    const msg = el('span', 'v2-ws-banner__text', '');
    msg.id = 'v2-ws-banner-text';
    const actionBtn = el('button', 'button button--compact v2-ws-banner__btn', 'Mở Lưu trữ & v2');
    actionBtn.type = 'button';
    actionBtn.addEventListener('click', () => {
      mystack.showView?.('settings');
      setTimeout(() => document.querySelector('[data-set-tab="storage"]')?.click(), 30);
    });
    banner.append(msg, actionBtn);
    const header = dash.querySelector('.dash-header');
    if (header && header.nextSibling) dash.insertBefore(banner, header.nextSibling);
    else dash.prepend(banner);
  }

  function updateDashboardBanner(wsInfo) {
    const banner = document.querySelector('#v2-ws-banner');
    const text = document.querySelector('#v2-ws-banner-text');
    if (!banner || !text || !wsInfo) return;
    if (wsInfo.hybridConflict || wsInfo.detectedV1 || !wsInfo.writable) {
      text.textContent = wsInfo.warning || (wsInfo.writable ? 'Phát hiện workspace v1.' : 'Workspace đang ở chế độ chỉ đọc.');
      banner.classList.toggle('notice--error', Boolean(wsInfo.hybridConflict || !wsInfo.writable));
      banner.hidden = false;
    } else {
      banner.hidden = true;
    }
  }

  function createStatCard(label, valueId) {
    const card = el('div', 'v2-storage-stat');
    const lbl = el('span', 'v2-storage-stat__label', label);
    const val = el('span', 'v2-storage-stat__value', '—');
    val.id = valueId;
    card.append(lbl, val);
    return card;
  }

  function injectStorageSettingsTab() {
    const tabList = document.querySelector('#set-sub-tabs');
    const form = document.querySelector('#settings-form');
    if (!tabList || !form || document.querySelector('#set-pane-storage')) return;

    const tabBtn = el('button', 'sub-tab', 'Lưu trữ & v2');
    tabBtn.type = 'button';
    tabBtn.setAttribute('role', 'tab');
    tabBtn.setAttribute('aria-selected', 'false');
    tabBtn.dataset.setTab = 'storage';
    tabList.append(tabBtn);

    const pane = el('div', 'set-pane');
    pane.id = 'set-pane-storage';
    pane.hidden = true;

    const wsCard = el('section', 'panel set-card');
    const wsHead = el('header', 'set-card__head');
    wsHead.append(el('h2', 'set-card__title', 'Quản lý lưu trữ workspace v2 (8 vùng)'));
    const wsActions = el('div', 'page-header__actions');
    const btnRefresh = el('button', 'button button--compact', 'Quét lại');
    btnRefresh.type = 'button';
    btnRefresh.id = 'v2-storage-refresh';
    const btnPreview = el('button', 'button button--compact', 'Xem trước dọn');
    btnPreview.type = 'button';
    btnPreview.id = 'v2-cleanup-preview';
    const btnApply = el('button', 'button button--primary button--compact', 'Dọn dẹp');
    btnApply.type = 'button';
    btnApply.id = 'v2-cleanup-apply';
    btnApply.disabled = true;
    wsActions.append(btnRefresh, btnPreview, btnApply);
    wsHead.append(wsActions);

    const wsBody = el('div', 'set-card__body');
    const summaryStrip = el('div', 'v2-storage-summary');
    summaryStrip.append(
      createStatCard('Tổng dung lượng', 'v2-stat-total'),
      createStatCard('Có thể thu hồi', 'v2-stat-reclaim'),
      createStatCard('Vùng sẵn sàng', 'v2-stat-regions')
    );

    const wsMeta = el('p', 'metric-card__sub v2-storage-meta', 'Chưa quét dung lượng.');
    wsMeta.id = 'v2-storage-meta';
    const tableWrap = el('div', 'table-wrap');
    const table = el('table', 'data-table');
    const thead = el('thead', 'data-table__head');
    const hrow = el('tr', 'data-table__row');
    ['Vùng', 'Đường dẫn', 'Dung lượng', 'Thu hồi', 'Ghi chú', ''].forEach(label => {
      const th = el('th', 'data-table__column', label);
      th.setAttribute('scope', 'col');
      hrow.append(th);
    });
    thead.append(hrow);
    const tbody = el('tbody', 'data-table__body');
    tbody.id = 'v2-storage-rows';
    table.append(thead, tbody);
    tableWrap.append(table);

    const cleanupInfo = el('p', 'notice v2-cleanup-info', '');
    cleanupInfo.id = 'v2-cleanup-info';
    cleanupInfo.hidden = true;
    const cleanupList = el('ul', 'v2-cleanup-list');
    cleanupList.id = 'v2-cleanup-list';
    cleanupList.hidden = true;

    wsBody.append(summaryStrip, wsMeta, tableWrap, cleanupInfo, cleanupList);
    wsCard.append(wsHead, wsBody);

    const migCard = el('section', 'panel set-card');
    const migHead = el('header', 'set-card__head');
    migHead.append(el('h2', 'set-card__title', 'Kiểm kê & chuyển đổi v1 → v2'));
    const migBody = el('div', 'set-card__body set-fields');

    const srcWrap = el('div', 'form-field');
    srcWrap.append(el('span', 'form-field__label', 'Thư mục nguồn (v1 hoặc v2 khi quay lui)'));
    const srcRow = el('div', 'v2-mig-field-row');
    const srcInput = el('input', 'field field--compact v2-mig-field-row__input');
    srcInput.id = 'v2-mig-src';
    srcInput.type = 'text';
    srcInput.placeholder = 'Để trống để kiểm kê workspace hiện tại';
    const srcBrowse = el('button', 'button button--compact v2-mig-browse', 'Chọn...');
    srcBrowse.type = 'button';
    srcBrowse.addEventListener('click', () => pickDirectoryInto(srcInput));
    srcRow.append(srcInput, srcBrowse);
    srcWrap.append(srcRow);

    const dstWrap = el('div', 'form-field');
    dstWrap.append(el('span', 'form-field__label', 'Thư mục đích'));
    const dstRow = el('div', 'v2-mig-field-row');
    const dstInput = el('input', 'field field--compact v2-mig-field-row__input');
    dstInput.id = 'v2-mig-dst';
    dstInput.type = 'text';
    dstInput.placeholder = 'Ví dụ: D:\\SnekBoxV2';
    const dstBrowse = el('button', 'button button--compact v2-mig-browse', 'Chọn...');
    dstBrowse.type = 'button';
    dstBrowse.addEventListener('click', () => pickDirectoryInto(dstInput));
    dstRow.append(dstInput, dstBrowse);
    dstWrap.append(dstRow);

    const migBar = el('div', 'filter-strip');
    const btnInspect = el('button', 'button button--compact', 'Kiểm kê chỉ đọc');
    btnInspect.type = 'button';
    btnInspect.id = 'v2-mig-inspect';
    const btnPlan = el('button', 'button button--compact', 'Lập kế hoạch');
    btnPlan.type = 'button';
    btnPlan.id = 'v2-mig-plan';
    const btnRun = el('button', 'button button--primary button--compact', 'Chạy chuyển đổi');
    btnRun.type = 'button';
    btnRun.id = 'v2-mig-run';
    const btnRollback = el('button', 'button button--compact', 'Xuất quay lui v1');
    btnRollback.type = 'button';
    btnRollback.id = 'v2-mig-rollback';
    migBar.append(btnInspect, btnPlan, btnRun, btnRollback);

    const migSummary = el('div', 'v2-mig-summary');
    migSummary.id = 'v2-mig-summary';
    migSummary.hidden = true;
    const migSummaryTitle = el('h3', 'v2-mig-summary__title', '');
    migSummaryTitle.id = 'v2-mig-summary-title';
    const migSummaryList = el('ul', 'v2-mig-summary__list');
    migSummaryList.id = 'v2-mig-summary-list';
    migSummary.append(migSummaryTitle, migSummaryList);

    const migOut = el('pre', 'code-editor v2-mig-output', '');
    migOut.id = 'v2-mig-output';
    migOut.hidden = true;
    migBody.append(srcWrap, dstWrap, migBar, migSummary, migOut);
    migCard.append(migHead, migBody);

    const uiCard = el('section', 'panel set-card');
    const uiHead = el('header', 'set-card__head');
    uiHead.append(el('h2', 'set-card__title', 'Chuyển dữ liệu giao diện (localStorage)'));
    const uiBody = el('div', 'set-card__body set-fields');

    const uiCheckWrap = el('label', 'v2-ui-transfer__check');
    const uiCheckInput = el('input', 'v2-ui-transfer__check-input');
    uiCheckInput.type = 'checkbox';
    uiCheckInput.id = 'v2-ui-include-ai';
    uiCheckInput.checked = false;
    uiCheckWrap.append(
      uiCheckInput,
      el('span', 'v2-ui-transfer__check-label', 'Kèm lịch sử trò chuyện trợ lý AI (chỉ chuyển khi được chọn)')
    );

    const uiRow = el('div', 'v2-ui-transfer__row');
    const btnUiExport = el('button', 'button button--compact', 'Xuất dữ liệu UI (JSON)');
    btnUiExport.type = 'button';
    btnUiExport.id = 'v2-ui-export';
    const btnUiPick = el('button', 'button button--compact', 'Chọn tệp JSON...');
    btnUiPick.type = 'button';
    btnUiPick.id = 'v2-ui-pick';
    const btnUiImport = el('button', 'button button--primary button--compact', 'Nhập dữ liệu UI');
    btnUiImport.type = 'button';
    btnUiImport.id = 'v2-ui-import';
    const uiFileInput = el('input', 'v2-ui-transfer__file');
    uiFileInput.type = 'file';
    uiFileInput.accept = '.json,application/json';
    uiFileInput.id = 'v2-ui-file';
    uiRow.append(btnUiExport, btnUiPick, btnUiImport, uiFileInput);

    const uiText = el('textarea', 'code-editor v2-ui-transfer__text', '');
    uiText.id = 'v2-ui-state-json';
    uiText.placeholder = 'Dán nội dung JSON mystack-ui-state.json hoặc bấm Xuất dữ liệu UI...';

    const uiStatus = el('p', 'notice v2-ui-transfer__status', '');
    uiStatus.id = 'v2-ui-status';
    uiStatus.hidden = true;

    uiBody.append(uiCheckWrap, uiRow, uiText, uiStatus);
    uiCard.append(uiHead, uiBody);

    pane.append(wsCard, migCard, uiCard);
    form.append(pane);

    const deactivateStorageTab = () => {
      pane.hidden = true;
      tabBtn.classList.remove('sub-tab--active');
      tabBtn.setAttribute('aria-selected', 'false');
    };

    const activateStorageTab = () => {
      tabList.querySelectorAll('[data-set-tab]').forEach(b => {
        const active = b.dataset.setTab === 'storage';
        b.classList.toggle('sub-tab--active', active);
        b.setAttribute('aria-selected', String(active));
      });
      form.querySelectorAll('.set-pane').forEach(p => {
        p.hidden = p.id !== 'set-pane-storage';
      });
      loadStorageOverview();
    };

    tabBtn.addEventListener('click', activateStorageTab);
    tabList.querySelectorAll('[data-set-tab]').forEach(b => {
      if (b.dataset.setTab !== 'storage') {
        b.addEventListener('click', deactivateStorageTab);
      }
    });

    const originalPaneIds = ['set-pane-general', 'set-pane-runtime', 'set-pane-license', 'set-pane-health'];
    const observer = new MutationObserver(() => {
      const anyOriginalVisible = originalPaneIds.some(id => {
        const node = document.getElementById(id);
        return node && !node.hidden;
      });
      if (anyOriginalVisible && !pane.hidden) {
        deactivateStorageTab();
      }
    });
    originalPaneIds.forEach(id => {
      const node = document.getElementById(id);
      if (node) {
        observer.observe(node, { attributes: true, attributeFilter: ['hidden'] });
      }
    });

    btnRefresh.addEventListener('click', loadStorageOverview);
    btnPreview.addEventListener('click', runCleanupPreview);
    btnApply.addEventListener('click', runCleanupApply);
    btnInspect.addEventListener('click', runMigInspect);
    btnPlan.addEventListener('click', runMigPlan);
    btnRun.addEventListener('click', runMigExecute);
    btnRollback.addEventListener('click', runMigRollback);
    btnUiExport.addEventListener('click', runUiStateExport);
    btnUiPick.addEventListener('click', () => uiFileInput.click());
    uiFileInput.addEventListener('change', handleUiStateFilePicked);
    btnUiImport.addEventListener('click', runUiStateImport);
  }

  function showUiTransferStatus(msg, isError) {
    const status = document.querySelector('#v2-ui-status');
    if (!status) return;
    status.textContent = msg;
    status.classList.toggle('notice--error', Boolean(isError));
    status.hidden = false;
  }

  function runUiStateExport() {
    const includeAi = Boolean(document.querySelector('#v2-ui-include-ai')?.checked);
    let pinnedSites = [];
    let assistantHistory = [];
    try {
      const parsedPins = JSON.parse(localStorage.getItem('mystack:pinned-sites') || '[]');
      if (Array.isArray(parsedPins)) pinnedSites = parsedPins;
    } catch {
      pinnedSites = [];
    }
    if (includeAi) {
      try {
        const parsedAi = JSON.parse(localStorage.getItem('mystack:ai-history') || '[]');
        if (Array.isArray(parsedAi)) assistantHistory = parsedAi;
      } catch {
        assistantHistory = [];
      }
    }
    const envelope = {
      format: 'mystack-ui-state',
      version: 1,
      exportedAt: new Date().toISOString(),
      pinnedSites,
      includeAssistantHistory: includeAi,
      assistantHistory
    };
    const jsonText = JSON.stringify(envelope, null, 2);
    const textarea = document.querySelector('#v2-ui-state-json');
    if (textarea) textarea.value = jsonText;
    try {
      const blob = new Blob([jsonText], { type: 'application/json;charset=utf-8' });
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = 'mystack-ui-state.json';
      document.body.append(link);
      link.click();
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
    } catch {
      showUiTransferStatus('Đã tạo JSON ở khung bên dưới (không tự tải tệp được).', false);
      return;
    }
    showUiTransferStatus(
      `Đã xuất ${pinnedSites.length} site ghim${includeAi ? ` và ${assistantHistory.length} tin nhắn trợ lý` : ''}.`,
      false
    );
  }

  function handleUiStateFilePicked(event) {
    const file = event.target?.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      const textarea = document.querySelector('#v2-ui-state-json');
      if (textarea) textarea.value = String(reader.result || '');
      showUiTransferStatus(`Đã nạp tệp ${file.name}. Bấm Nhập dữ liệu UI để áp dụng.`, false);
    };
    reader.readAsText(file, 'utf-8');
    event.target.value = '';
  }

  function runUiStateImport() {
    const raw = document.querySelector('#v2-ui-state-json')?.value.trim() || '';
    if (!raw) {
      showUiTransferStatus('Vui lòng dán JSON hoặc chọn tệp mystack-ui-state.json.', true);
      return;
    }
    let data = null;
    try {
      data = JSON.parse(raw);
    } catch {
      showUiTransferStatus('Nội dung JSON không hợp lệ.', true);
      return;
    }
    if (!data || data.format !== 'mystack-ui-state' || !Array.isArray(data.pinnedSites)) {
      showUiTransferStatus('Tệp không đúng định dạng mystack-ui-state.', true);
      return;
    }
    const cleanPins = data.pinnedSites.filter(s => typeof s === 'string' && s.trim().length > 0);
    const mergedPins = new Set(cleanPins);
    if (mystack.state?.pinnedSites instanceof Set) {
      mystack.state.pinnedSites.forEach(s => mergedPins.add(s));
      mystack.state.pinnedSites = mergedPins;
    }
    if (typeof mystack.savePinnedSites === 'function') {
      mystack.savePinnedSites();
    } else {
      localStorage.setItem('mystack:pinned-sites', JSON.stringify([...mergedPins]));
    }
    const includeAi = Boolean(document.querySelector('#v2-ui-include-ai')?.checked);
    let aiImported = 0;
    if (includeAi && Array.isArray(data.assistantHistory)) {
      const trimmed = data.assistantHistory.slice(-30);
      localStorage.setItem('mystack:ai-history', JSON.stringify(trimmed));
      aiImported = trimmed.length;
    }
    showUiTransferStatus(
      `Đã nhập ${cleanPins.length} site ghim (tổng ${mergedPins.size})${aiImported > 0 ? ` và ${aiImported} tin nhắn trợ lý` : ''}.`,
      false
    );
    mystack.toast?.('Đã nhập dữ liệu giao diện.', 'success');
  }

  async function pickDirectoryInto(input) {
    const res = await window.api.pickFolder().catch(() => null);
    if (res?.ok && res.data?.path) {
      input.value = res.data.path;
    }
  }

  function setMigrationBusy(busy) {
    migrationBusy = busy;
    ['v2-mig-inspect', 'v2-mig-plan', 'v2-mig-run', 'v2-mig-rollback'].forEach(id => {
      const btn = document.getElementById(id);
      if (btn) btn.disabled = busy;
    });
  }

  async function loadStorageOverview() {
    const rows = document.querySelector('#v2-storage-rows');
    const meta = document.querySelector('#v2-storage-meta');
    const totalEl = document.querySelector('#v2-stat-total');
    const reclaimEl = document.querySelector('#v2-stat-reclaim');
    const regionsEl = document.querySelector('#v2-stat-regions');
    if (!rows || !meta) return;
    const [infoRes, stRes] = await Promise.all([
      window.api.workspaceInfo().catch(() => null),
      window.api.storageOverview().catch(() => null)
    ]);
    if (infoRes?.ok && infoRes.data) {
      updateDashboardBanner(infoRes.data);
      meta.textContent = `Root: ${infoRes.data.root} · Layout: ${infoRes.data.layout} · Ghi: ${infoRes.data.writable ? 'Có' : 'Khóa'}`;
    }
    if (!stRes?.ok || !Array.isArray(stRes.data)) return;
    const totalBytes = stRes.data.reduce((sum, r) => sum + (Number(r.bytes) || 0), 0);
    const reclaimBytes = stRes.data.reduce((sum, r) => sum + (Number(r.reclaimableBytes) || 0), 0);
    const readyCount = stRes.data.filter(r => r.exists).length;
    if (totalEl) totalEl.textContent = mystack.formatBytes(totalBytes);
    if (reclaimEl) reclaimEl.textContent = mystack.formatBytes(reclaimBytes);
    if (regionsEl) regionsEl.textContent = `${readyCount}/${stRes.data.length}`;

    rows.replaceChildren(...stRes.data.map(r => {
      const tr = el('tr', 'data-table__row');
      tr.append(
        el('td', 'data-table__cell', r.label),
        el('td', 'data-table__cell', r.path),
        el('td', 'data-table__cell', mystack.formatBytes(r.bytes)),
        el('td', 'data-table__cell', mystack.formatBytes(r.reclaimableBytes)),
        el('td', 'data-table__cell', r.lockedReason || 'Sẵn sàng')
      );
      const actCell = el('td', 'data-table__cell');
      const openBtn = el('button', 'button button--quiet button--compact', 'Mở');
      openBtn.type = 'button';
      openBtn.addEventListener('click', () => window.api.openPath(r.key));
      actCell.append(openBtn);
      tr.append(actCell);
      return tr;
    }));
  }

  function renderCleanupList(items) {
    const list = document.querySelector('#v2-cleanup-list');
    if (!list) return;
    if (!Array.isArray(items) || items.length === 0) {
      list.replaceChildren();
      list.hidden = true;
      return;
    }
    list.replaceChildren(...items.slice(0, 100).map(item => {
      const li = el('li', 'v2-cleanup-item');
      const pathSpan = el('span', 'v2-cleanup-item__path', `[${item.category || 'tmp'}] ${item.path || ''}`);
      const metaSpan = el(
        'span',
        'v2-cleanup-item__meta',
        `${mystack.formatBytes(Number(item.bytes) || 0)} · ${item.reason || ''}`
      );
      li.append(pathSpan, metaSpan);
      return li;
    }));
    list.hidden = false;
  }

  async function runCleanupPreview() {
    const info = document.querySelector('#v2-cleanup-info');
    const applyBtn = document.querySelector('#v2-cleanup-apply');
    const res = await window.api.cleanupPreview(24, 30).catch(() => null);
    if (!res?.ok || !res.data) {
      mystack.toast?.(res?.error || 'Không quét được kế hoạch dọn dẹp.', 'error');
      return;
    }
    activeCleanupPlanId = res.data.planId;
    info.textContent = `Kế hoạch ${activeCleanupPlanId}: ${res.data.items.length} mục, có thể thu hồi ${mystack.formatBytes(res.data.totalBytes)}.`;
    info.hidden = false;
    renderCleanupList(res.data.items);
    applyBtn.disabled = res.data.items.length === 0;
  }

  async function runCleanupApply() {
    if (!activeCleanupPlanId) return;
    const applyBtn = document.querySelector('#v2-cleanup-apply');
    const info = document.querySelector('#v2-cleanup-info');
    const res = await window.api.cleanupApply(activeCleanupPlanId).catch(() => null);
    if (!res?.ok || !res.data) {
      mystack.toast?.(res?.error || 'Không thực thi được dọn dẹp.', 'error');
      return;
    }
    activeCleanupPlanId = '';
    applyBtn.disabled = true;
    renderCleanupList([]);
    info.textContent = `Đã xóa ${res.data.removedCount} mục, thu hồi ${mystack.formatBytes(res.data.reclaimedBytes)}.`;
    loadStorageOverview();
  }

  function showMigOutput(title, payload) {
    const box = document.querySelector('#v2-mig-summary');
    const titleEl = document.querySelector('#v2-mig-summary-title');
    const listEl = document.querySelector('#v2-mig-summary-list');
    const out = document.querySelector('#v2-mig-output');
    if (box && titleEl && listEl) {
      titleEl.textContent = title;
      const lines = [];
      if (payload?.error) lines.push(`Lỗi: ${payload.error}`);
      if (payload?.sourceRoot) lines.push(`Nguồn: ${payload.sourceRoot}`);
      if (payload?.targetRoot) lines.push(`Đích: ${payload.targetRoot}`);
      if (payload?.outputRoot) lines.push(`Thư mục xuất: ${payload.outputRoot}`);
      if (payload?.layout) lines.push(`Layout: ${payload.layout}`);
      if (payload?.status) lines.push(`Trạng thái: ${payload.status}`);
      if (typeof payload?.totalBytes === 'number') lines.push(`Dung lượng: ${mystack.formatBytes(payload.totalBytes)}`);
      if (Array.isArray(payload?.inventory)) lines.push(`Số hạng mục kiểm kê: ${payload.inventory.length}`);
      if (Array.isArray(payload?.steps)) lines.push(`Số bước thực thi: ${payload.steps.length}`);
      if (typeof payload?.copiedFiles === 'number') lines.push(`Đã sao chép: ${payload.copiedFiles} tệp`);
      if (Array.isArray(payload?.warnings) && payload.warnings.length > 0) {
        payload.warnings.forEach(w => lines.push(`Cảnh báo: ${w}`));
      }
      if (lines.length === 0) lines.push('Đã nhận kết quả chi tiết ở khung JSON bên dưới.');
      listEl.replaceChildren(...lines.map(text => el('li', 'v2-mig-summary__item', text)));
      box.hidden = false;
    }
    if (out) {
      out.textContent = JSON.stringify(payload, null, 2);
      out.hidden = false;
    }
  }

  async function runMigInspect() {
    if (migrationBusy) return;
    setMigrationBusy(true);
    try {
      const src = document.querySelector('#v2-mig-src')?.value.trim() || null;
      const res = await window.api.migrationInspect(src).catch(() => null);
      showMigOutput('Kết quả kiểm kê chỉ đọc', res?.ok ? res.data : { error: res?.error || 'Lỗi kiểm kê' });
    } finally {
      setMigrationBusy(false);
    }
  }

  async function runMigPlan() {
    if (migrationBusy) return;
    const src = document.querySelector('#v2-mig-src')?.value.trim() || '';
    const dst = document.querySelector('#v2-mig-dst')?.value.trim() || '';
    if (!src || !dst) {
      mystack.toast?.('Nhập đầy đủ thư mục nguồn và đích.', 'warning');
      return;
    }
    setMigrationBusy(true);
    try {
      const res = await window.api.migrationPlan(src, dst).catch(() => null);
      showMigOutput('Kế hoạch chuyển đổi v1 → v2', res?.ok ? res.data : { error: res?.error || 'Lỗi lập kế hoạch' });
    } finally {
      setMigrationBusy(false);
    }
  }

  async function runMigExecute() {
    if (migrationBusy) return;
    const src = document.querySelector('#v2-mig-src')?.value.trim() || '';
    const dst = document.querySelector('#v2-mig-dst')?.value.trim() || '';
    if (!src || !dst) {
      mystack.toast?.('Nhập đầy đủ thư mục nguồn và đích.', 'warning');
      return;
    }
    if (!window.confirm(`Xác nhận chuyển đổi dữ liệu từ "${src}" sang "${dst}"?\n(Nguồn v1 được giữ nguyên chỉ đọc.)`)) {
      return;
    }
    setMigrationBusy(true);
    try {
      const res = await window.api.migrationRun(src, dst).catch(() => null);
      showMigOutput('Kết quả chuyển đổi v1 → v2', res?.ok ? res.data : { error: res?.error || 'Lỗi chuyển đổi' });
    } finally {
      setMigrationBusy(false);
    }
  }

  async function runMigRollback() {
    if (migrationBusy) return;
    const v2 = document.querySelector('#v2-mig-src')?.value.trim() || '';
    const out = document.querySelector('#v2-mig-dst')?.value.trim() || '';
    if (!v2 || !out) {
      mystack.toast?.('Nhập thư mục v2 ở ô nguồn và thư mục xuất v1 ở ô đích.', 'warning');
      return;
    }
    if (!window.confirm(`Xác nhận xuất bản quay lui v1 từ "${v2}" ra "${out}"?`)) {
      return;
    }
    setMigrationBusy(true);
    try {
      const res = await window.api.migrationRollbackExport(v2, out).catch(() => null);
      showMigOutput('Kết quả xuất quay lui v1', res?.ok ? res.data : { error: res?.error || 'Lỗi xuất quay lui' });
    } finally {
      setMigrationBusy(false);
    }
  }

  document.addEventListener('DOMContentLoaded', () => {
    injectDashboardBanner();
    injectStorageSettingsTab();
    window.api.workspaceInfo().then(res => {
      if (res?.ok && res.data) updateDashboardBanner(res.data);
    }).catch(() => {});
  });
})();
