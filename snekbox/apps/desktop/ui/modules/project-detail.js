(() => {
  const snekbox = window.SnekBox;
  let currentDetail = null;
  let activeTab = 'overview';
  let logMode = 'recent';
  let logCursors = null;
  let logGroupsCache = [];
  let logUnattributedCache = [];
  let discardedGroups = 0;
  let logVersion = 0;
  let detailVersion = 0;
  let logReading = false;
  let readPending = false;
  let snapshotPending = false;
  let logQuery = '';
  let logLevel = 'all';

  const logPoller = snekbox.createPoller(() => loadProjectLogs({ appendSince: true }), 2500);

  function canReadLogs() {
    return Boolean(currentDetail && activeTab === 'logs' && snekbox.state.activeView === 'project-detail');
  }

  function syncLogPolling() {
    logPoller.setEnabled(canReadLogs() && !snapshotPending && logMode === 'since' && snekbox.isWindowVisible());
  }

  function switchTab(tab) {
    if (tab !== activeTab) {
      logVersion++;
      snapshotPending = false;
    }
    activeTab = tab;
    document.querySelectorAll('[data-pd-tab]').forEach(btn => {
      btn.classList.toggle('sub-tab--active', btn.dataset.pdTab === tab);
    });
    ['overview', 'env', 'database', 'git', 'logs', 'deploy', 'backup'].forEach(key => {
      const panel = document.querySelector(`#pd-panel-${key}`);
      if (panel) panel.hidden = key !== tab;
    });
    syncLogPolling();
    if (tab === 'logs' && logMode === 'recent') loadProjectLogs();
  }

  async function openCodeLocation(filePath, line = 1) {
    if (!currentDetail || !filePath) return;
    const res = await snekbox.invokeData(() => window.api.projectLogsOpenLocation({
      name: currentDetail.site.name,
      filePath,
      line
    }));
    if (!res) return;
    if (!res.supportsGotoLine) {
      await navigator.clipboard?.writeText(res.copyText).catch(() => {});
      snekbox.toast(`Editor không hỗ trợ nhảy dòng — đã sao chép ${res.copyText}`, 'info');
    } else {
      snekbox.toast(`Đã mở ${res.filePath}:${res.line}`, 'success');
    }
  }

  function buildErrorCard(group) {
    const card = snekbox.makeEl('article', `log-error-card log-error-card--${group.severity === 'warning' ? 'warning' : 'error'}`);
    const head = snekbox.makeEl('div', 'log-error-card__head');
    const badges = snekbox.makeEl('div', 'log-error-card__badges');
    badges.append(
      snekbox.makeEl('span', `status ${group.severity === 'warning' ? 'status--warning' : 'status--danger'}`, group.type),
      snekbox.makeEl('span', 'tag-badge tag-badge--accent', `×${group.count}`)
    );
    if (group.vendorOnly) {
      badges.append(snekbox.makeEl('span', 'tag-badge', 'Chỉ trong thư viện (vendor)'));
    }
    if (group.target?.deleted) {
      badges.append(snekbox.makeEl('span', 'tag-badge tag-badge--danger', 'Tệp đã xóa'));
    }
    if (group.sourceLabel) {
      badges.append(snekbox.makeEl('span', 'tag-badge', group.sourceLabel));
    }
    head.append(badges, snekbox.makeEl('span', 'log-error-card__time', group.lastSeen || '—'));
    card.append(head, snekbox.makeEl('p', 'log-error-card__msg', group.message || ''));

    if (group.target?.file) {
      const locWrap = snekbox.makeEl('div', 'log-error-card__location');
      const displayLoc = `${group.target.relativePath || group.target.file}:${group.target.line || 1}`;
      const copyLoc = `${group.target.file}:${group.target.line || 1}`;
      const canOpen = Boolean(group.target.inProject && group.target.exists);
      const locBtn = snekbox.makeEl('button', canOpen ? 'log-location-btn' : 'log-location-btn log-location-btn--disabled', displayLoc);
      locBtn.type = 'button';
      if (canOpen) {
        locBtn.title = 'Mở đúng file và dòng trong editor đã cấu hình';
        locBtn.addEventListener('click', () => openCodeLocation(group.target.file, group.target.line || 1));
      } else {
        locBtn.disabled = true;
        locBtn.title = group.target.deleted ? 'Tệp không còn tồn tại trên máy' : 'Tệp không thuộc dự án';
      }
      const copyBtn = snekbox.button('Sao chép path:dòng', () => {
        navigator.clipboard?.writeText(copyLoc).then(() => snekbox.toast(`Đã sao chép ${copyLoc}`, 'success'));
      }, false, 'quiet');
      locWrap.append(locBtn, copyBtn);
      card.append(locWrap);
    }

    if (group.bladeInfo?.note) {
      card.append(snekbox.makeEl('p', 'log-blade-note', group.bladeInfo.note));
      if (!group.bladeInfo.bladeLineMapped && group.bladeInfo.bladeFile && group.bladeInfo.bladeExists) {
        const bladeBtn = snekbox.button('Mở file Blade nguồn (dòng 1)', () => openCodeLocation(group.bladeInfo.bladeFile, 1), false, 'quiet');
        card.append(bladeBtn);
      }
    }

    const details = snekbox.makeEl('details', 'log-trace-details');
    details.append(snekbox.makeEl('summary', 'log-trace-details__summary', `Stack trace (${(group.frames || []).length} khung) & log thô`));
    if ((group.frames || []).length) {
      const fList = snekbox.makeEl('div', 'log-frame-list');
      for (const f of group.frames) {
        const row = snekbox.makeEl('div', f.isVendor ? 'log-frame-row log-frame-row--vendor' : 'log-frame-row');
        const label = `${f.relativePath || f.file}:${f.line || 1}`;
        const canOpen = Boolean(f.inProject && f.exists);
        const fBtn = snekbox.makeEl('button', canOpen ? 'log-location-btn' : 'log-location-btn log-location-btn--disabled', label);
        fBtn.type = 'button';
        if (canOpen) fBtn.addEventListener('click', () => openCodeLocation(f.file, f.line || 1));
        else fBtn.disabled = true;
        row.append(fBtn, snekbox.makeEl('span', 'log-frame-row__call', f.call || ''));
        fList.append(row);
      }
      details.append(fList);
    }
    details.append(snekbox.makeEl('pre', 'console-box', group.rawSample || ''));
    card.append(details);
    return card;
  }

  function mergeGroupLists(existing, incoming) {
    const map = new Map();
    for (const g of existing) map.set(g.key, { ...g });
    for (const g of incoming) {
      const prev = map.get(g.key);
      if (prev) {
        prev.count += g.count;
        if (g.lastSeen && (!prev.lastSeen || g.lastSeen >= prev.lastSeen)) {
          prev.lastSeen = g.lastSeen;
          prev.rawSample = g.rawSample;
          prev.frames = g.frames;
        }
      } else {
        map.set(g.key, { ...g });
      }
    }
    const sorted = [...map.values()].sort((a, b) => String(b.lastSeen || '').localeCompare(String(a.lastSeen || '')));
    const kept = [];
    let bytes = 0;
    for (const group of sorted) {
      const size = JSON.stringify(group).length * 3;
      if (kept.length >= 80 || bytes + size > 512 * 1024) {
        discardedGroups++;
        continue;
      }
      bytes += size;
      kept.push(group);
    }
    return kept;
  }

  function renderProjectLogsView(meta = {}) {
    const body = document.querySelector('#pd-logs-body');
    if (!body) return;
    const q = logQuery.trim().toLowerCase();
    const filterFn = g => {
      if (logLevel !== 'all' && g.severity !== logLevel) return false;
      if (q && !`${g.type} ${g.message} ${g.target?.file || ''}`.toLowerCase().includes(q)) return false;
      return true;
    };

    const toolbar = snekbox.makeEl('div', 'pd-log-toolbar');
    const sinceBtn = snekbox.button(
      logMode === 'since' ? '● Đang theo dõi từ bây giờ' : 'Theo dõi từ bây giờ',
      async () => {
        if (!canReadLogs()) return;
        const version = ++logVersion;
        snapshotPending = true;
        syncLogPolling();
        const name = currentDetail.site.name;
        const snap = await snekbox.invokeData(() => window.api.projectLogsSnapshot(name));
        if (version !== logVersion || !canReadLogs()) return;
        snapshotPending = false;
        if (!snap) {
          syncLogPolling();
          return;
        }
        logCursors = snap.cursors;
        logMode = 'since';
        logGroupsCache = [];
        logUnattributedCache = [];
        discardedGroups = 0;
        renderProjectLogsView({ rotatedFiles: [], ignoredOtherSites: 0 });
        syncLogPolling();
        snekbox.toast('Đã ghi nhớ vị trí đọc log. Sẽ chỉ hiển thị lỗi vừa phát sinh.', 'info');
      },
      false,
      logMode === 'since' ? 'primary' : ''
    );
    const recentBtn = snekbox.button('Xem lịch sử gần đây', async () => {
      logVersion++;
      snapshotPending = false;
      logMode = 'recent';
      logCursors = null;
      syncLogPolling();
      await loadProjectLogs({ appendSince: false });
    }, false, logMode === 'recent' ? 'primary' : 'quiet');
    const refreshBtn = snekbox.button('↻ Làm mới', () => loadProjectLogs({ appendSince: logMode === 'since', refresh: true }), false, 'quiet');
    const searchInput = snekbox.makeEl('input', 'field field--compact pd-log-search');
    searchInput.type = 'search';
    searchInput.placeholder = 'Lọc lỗi, thông báo, tên file…';
    searchInput.value = logQuery;
    searchInput.addEventListener('input', () => {
      logQuery = searchInput.value;
      renderProjectLogsView(meta);
    });
    const levelSel = snekbox.makeEl('select', 'field field--compact');
    levelSel.append(
      Object.assign(snekbox.makeEl('option', 'field__option', 'Mọi mức độ'), { value: 'all' }),
      Object.assign(snekbox.makeEl('option', 'field__option', 'Lỗi (Error/Fatal)'), { value: 'error' }),
      Object.assign(snekbox.makeEl('option', 'field__option', 'Cảnh báo (Warning)'), { value: 'warning' })
    );
    levelSel.value = logLevel;
    levelSel.addEventListener('change', () => {
      logLevel = levelSel.value;
      renderProjectLogsView(meta);
    });
    const fullLogBtn = snekbox.button('Mở Nhật ký đầy đủ', () => snekbox.modules.logs?.openFor('php'), false, 'quiet');
    toolbar.append(sinceBtn, recentBtn, refreshBtn, searchInput, levelSel, fullLogBtn);

    const metaBar = snekbox.makeEl('div', 'pd-log-meta');
    const projFiltered = logGroupsCache.filter(filterFn);
    const unattrFiltered = logUnattributedCache.filter(filterFn);
    metaBar.append(
      snekbox.makeEl('span', 'tag-badge', logMode === 'since' ? 'Chế độ: Từ mốc theo dõi' : 'Chế độ: Lịch sử gần đây'),
      snekbox.makeEl('span', 'tag-badge', `${projFiltered.length} nhóm lỗi dự án`),
      snekbox.makeEl('span', 'tag-badge', `${unattrFiltered.length} lỗi chưa xác định dự án`)
    );
    if (meta.ignoredOtherSites) {
      metaBar.append(snekbox.makeEl('span', 'tag-badge', `Đã ẩn ${meta.ignoredOtherSites} lỗi của site khác`));
    }
    if (meta.rotatedFiles?.length) {
      metaBar.append(snekbox.makeEl('span', 'tag-badge tag-badge--accent', `Log xoay vòng: ${meta.rotatedFiles.join(', ')}`));
    }
    if (meta.skippedFiles?.length) {
      metaBar.append(snekbox.makeEl('span', 'tag-badge', `Đã rút gọn dòng log quá dài trong ${meta.skippedFiles.join(', ')}`));
    }
    if (meta.omittedEvents) {
      metaBar.append(snekbox.makeEl('span', 'tag-badge', `Đã bỏ ${meta.omittedEvents} lỗi vượt giới hạn lượt đọc`));
    }
    if (discardedGroups) {
      metaBar.append(snekbox.makeEl('span', 'tag-badge', `Đã bỏ ${discardedGroups} nhóm khỏi bộ nhớ đệm`));
    }

    const listWrap = snekbox.makeEl('div', 'log-error-list');
    if (projFiltered.length) {
      listWrap.replaceChildren(...projFiltered.map(buildErrorCard));
    } else {
      listWrap.append(snekbox.makeEl('p', 'conflict-row__reason', logMode === 'since' ? 'Chưa có lỗi PHP mới nào của dự án này kể từ lúc bấm Theo dõi từ bây giờ.' : 'Chưa phát hiện lỗi PHP nào thuộc dự án này.'));
    }

    const nodes = [toolbar, metaBar, listWrap];
    if (unattrFiltered.length) {
      const unattr = snekbox.makeEl('details', 'log-unattributed');
      unattr.append(snekbox.makeEl('summary', 'log-unattributed__summary', `Lỗi chưa xác định dự án (${unattrFiltered.length})`));
      const unBody = snekbox.makeEl('div', 'log-error-list log-unattributed__body');
      unBody.replaceChildren(...unattrFiltered.map(buildErrorCard));
      unattr.append(unBody);
      nodes.push(unattr);
    }

    body.replaceChildren(...nodes);
  }

  async function loadProjectLogs({ appendSince = false, refresh = false } = {}) {
    if (!canReadLogs() || snapshotPending || !snekbox.isWindowVisible()) return;
    if (logReading) {
      readPending = { refresh: refresh || Boolean(readPending?.refresh) };
      return;
    }
    logReading = true;
    const version = logVersion;
    const name = currentDetail.site.name;
    const mode = logMode;
    try {
      const response = await window.api.projectLogsRead({
        name, mode, refresh, cursors: mode === 'since' ? logCursors : null
      }).catch(error => ({ ok: false, error: error.message }));
      if (version !== logVersion || !canReadLogs() || !snekbox.isWindowVisible()) return;
      const res = await snekbox.invokeData(() => response);
      if (!res || version !== logVersion || !canReadLogs() || !snekbox.isWindowVisible()) return;
      logCursors = res.nextCursors || logCursors;
      if (appendSince && !res.projectGroups?.length && !res.unattributedGroups?.length &&
          !res.rotatedFiles?.length && !res.skippedFiles?.length && !res.ignoredOtherSites && !res.omittedEvents) return;
      if (!appendSince) discardedGroups = 0;
      logGroupsCache = mergeGroupLists(appendSince ? logGroupsCache : [], res.projectGroups || []);
      logUnattributedCache = mergeGroupLists(appendSince ? logUnattributedCache : [], res.unattributedGroups || []);
      renderProjectLogsView(res);
    } finally {
      logReading = false;
      if (readPending) {
        const { refresh: refreshPending } = readPending;
        readPending = false;
        loadProjectLogs({ appendSince: logMode === 'since', refresh: refreshPending });
      }
    }
  }

  function renderDetail(detail) {
    currentDetail = detail;
    const site = detail.site;
    document.querySelector('#pd-title').textContent = site.host;
    document.querySelector('#pd-type-badge').textContent = site.type.toUpperCase();
    const stBadge = document.querySelector('#pd-status-badge');
    stBadge.className = `status${site.enabled !== false ? ' status--running' : ''}`;
    stBadge.textContent = site.enabled !== false ? 'Đang chạy' : 'Đang tắt';
    document.querySelector('#pd-path').textContent = site.directory;
    document.querySelector('#pd-size').textContent = `Dung lượng: ${snekbox.formatBytes(detail.sizeBytes)}`;
    document.querySelector('#pd-db-label').textContent = `DB: ${site.dbName || 'Chưa gắn'}`;
    document.querySelector('#pd-last-opened').textContent = `Mở cuối: ${site.lastOpenedAt ? snekbox.timeAgo(site.lastOpenedAt) : '—'}`;
    document.querySelector('#pd-open-admin').hidden = !site.adminPath;
    document.querySelector('#pd-open-nasani').hidden = site.type !== 'nasani';
    document.querySelector('#pd-note-tag').value = site.tag || '';
    document.querySelector('#pd-note-color').value = site.color || '';
    document.querySelector('#pd-note-text').value = site.note || '';
    document.querySelector('#pd-env-editor').value = detail.env?.content || '';

    const dbBody = document.querySelector('#pd-database-body');
    if (site.dbName) {
      const info = snekbox.makeEl('p', 'validator-item__detail', `Database liên kết: ${site.dbName} (${(detail.tables || []).length} bảng).`);
      const acts = snekbox.makeEl('div', 'filter-strip');
      const port = snekbox.state.current?.settings?.apachePort || 80;
      acts.append(
        snekbox.button('Mở phpMyAdmin ↗', () => snekbox.request(() => window.api.openUrl(`http://127.0.0.1:${port}/phpmyadmin/index.php?route=/database/structure&db=${encodeURIComponent(site.dbName)}`)), false, 'primary'),
        snekbox.button('Backup Database', () => snekbox.request(() => window.api.backupDatabase(site.dbName), `Đã backup ${site.dbName}.`)),
        snekbox.button('Quản lý tất cả DB', () => snekbox.showView('databases'), false, 'quiet')
      );
      const tblWrap = snekbox.makeEl('div', 'chip-group');
      (detail.tables || []).slice(0, 60).forEach(t => tblWrap.append(snekbox.makeEl('span', 'tag-badge', t)));
      dbBody.replaceChildren(info, acts, tblWrap);
    } else {
      dbBody.replaceChildren(snekbox.progress.emptyState({
        title: 'Chưa phát hiện database',
        desc: 'Kiểm tra biến DB_DATABASE trong tab .env hoặc mở Database Manager.',
        actionLabel: 'Mở tab .env',
        onAction: () => switchTab('env')
      }));
    }

    const gitBody = document.querySelector('#pd-git-body');
    if (detail.gitStatus?.isRepo) {
      const info = snekbox.makeEl('p', 'validator-item__detail', `Branch: ${detail.gitStatus.branch} · ${detail.gitStatus.files.length} tệp thay đổi.`);
      gitBody.replaceChildren(info, snekbox.button('Mở Git Manager cho dự án này', () => snekbox.modules.git?.openForSite(site.name), false, 'primary'));
    } else {
      gitBody.replaceChildren(snekbox.progress.emptyState({
        title: 'Chưa phải Git repository',
        desc: 'Mở Git Manager để tạo .gitignore hoặc quản lý dự án khác.',
        actionLabel: 'Mở Git Manager',
        onAction: () => snekbox.modules.git?.openForSite(site.name)
      }));
    }

    const deployBody = document.querySelector('#pd-deploy-body');
    const isVip = Boolean(snekbox.state.current?.vipActive);
    deployBody.replaceChildren(snekbox.progress.emptyState({
      title: isVip ? 'Triển khai lên Hosting' : 'Deploy Hosting yêu cầu Key VIP',
      desc: isVip ? `Mở trình Deploy đã chọn sẵn dự án ${site.name}.` : 'Nhập Key VIP trong Cài đặt để mở khóa Deploy Hosting.',
      actionLabel: isVip ? 'Mở Deploy Hosting' : 'Mở Cài đặt',
      onAction: () => isVip ? snekbox.modules.deploy?.openForSite(site.name) : snekbox.showView('settings')
    }));

    const bkBody = document.querySelector('#pd-backup-body');
    const createBkBtn = snekbox.button('📦 Tạo Backup dự án này', async () => {
      const res = await snekbox.invokeData(() => window.api.backupCreate({ name: site.name, type: site.dbName ? 'full' : 'source' }));
      if (res) {
        snekbox.toast(`Đã tạo backup ${res.file}.`, 'success');
        open(site.name, 'backup');
      }
    }, false, 'primary');
    const bkList = snekbox.makeEl('ul', 'activity-list');
    if ((detail.backups || []).length) {
      bkList.replaceChildren(...detail.backups.map(b => {
        const li = snekbox.makeEl('li', 'activity-item');
        const bBody = snekbox.makeEl('div', 'activity-item__body');
        bBody.append(
          snekbox.makeEl('strong', 'activity-item__title', `${b.type.toUpperCase()} · ${b.file}`),
          snekbox.makeEl('span', 'activity-item__meta', `${snekbox.formatBytes(b.sizeBytes)} · ${snekbox.timeAgo(b.createdAt)}`)
        );
        li.append(bBody, snekbox.button('Mở Backup Center', () => snekbox.showView('backup'), false, 'quiet'));
        return li;
      }));
    } else {
      const li = snekbox.makeEl('li', 'activity-item');
      li.append(snekbox.makeEl('span', 'activity-item__meta', 'Chưa có bản backup nào cho dự án này.'));
      bkList.append(li);
    }
    bkBody.replaceChildren(createBkBtn, bkList);
  }

  async function open(siteName, tab = 'overview') {
    const version = ++detailVersion;
    logVersion++;
    snapshotPending = false;
    const previousDetail = currentDetail;
    currentDetail = null;
    syncLogPolling();
    if (snekbox.state.selectedSiteDetail !== siteName) {
      logMode = 'recent';
      logCursors = null;
      logGroupsCache = [];
      logUnattributedCache = [];
      discardedGroups = 0;
      document.querySelector('#pd-logs-body')?.replaceChildren();
    }
    snekbox.state.selectedSiteDetail = siteName;
    snekbox.showView('project-detail');
    const detail = await snekbox.invokeData(() => window.api.projectDetail(siteName));
    if (version !== detailVersion || snekbox.state.activeView !== 'project-detail') return;
    if (detail) renderDetail(detail);
    else if (previousDetail?.site.name === siteName) currentDetail = previousDetail;
    switchTab(tab);
    if (detail) window.api.projectMarkOpened(siteName).catch(() => {});
  }

  function init() {
    document.querySelector('#pd-back-btn')?.addEventListener('click', () => snekbox.showView('sites'));
    window.addEventListener('snekbox-view-change', () => {
      if (snekbox.state.activeView !== 'project-detail') {
        detailVersion++;
        logVersion++;
        snapshotPending = false;
      }
      syncLogPolling();
    });
    window.addEventListener('snekbox-window-visibility', syncLogPolling);
    document.addEventListener('visibilitychange', syncLogPolling);
    document.querySelector('#pd-start-work')?.addEventListener('click', () => {
      if (currentDetail) snekbox.modules.projects?.openWorkspaceLaunch(currentDetail.site.name);
    });
    document.querySelectorAll('[data-pd-tab]').forEach(btn => {
      btn.addEventListener('click', () => switchTab(btn.dataset.pdTab));
    });
    document.querySelector('#pd-open-web')?.addEventListener('click', () => {
      if (!currentDetail) return;
      const s = currentDetail.site;
      const cfg = snekbox.state.current.settings;
      snekbox.request(() => window.api.openUrl(`${s.https ? 'https://' : 'http://'}${s.host}:${s.https ? cfg.apacheSslPort : cfg.apachePort}`));
    });
    document.querySelector('#pd-open-admin')?.addEventListener('click', () => {
      if (!currentDetail?.site?.adminPath) return;
      const s = currentDetail.site;
      const cfg = snekbox.state.current.settings;
      snekbox.request(() => window.api.openUrl(`${s.https ? 'https://' : 'http://'}${s.host}:${s.https ? cfg.apacheSslPort : cfg.apachePort}${s.adminPath}`));
    });
    document.querySelector('#pd-open-editor')?.addEventListener('click', () => {
      if (currentDetail) snekbox.request(() => window.api.openEditor(currentDetail.site.name));
    });
    document.querySelector('#pd-open-terminal')?.addEventListener('click', () => {
      if (currentDetail) snekbox.modules.terminal?.openForSite(currentDetail.site.name);
    });
    document.querySelector('#pd-open-pma')?.addEventListener('click', () => {
      if (!currentDetail) return;
      const port = snekbox.state.current?.settings?.apachePort || 80;
      const db = currentDetail.site.dbName;
      const url = db
        ? `http://127.0.0.1:${port}/phpmyadmin/index.php?route=/database/structure&db=${encodeURIComponent(db)}`
        : `http://127.0.0.1:${port}/phpmyadmin/`;
      snekbox.request(() => window.api.openUrl(url));
    });
    document.querySelector('#pd-clear-cache')?.addEventListener('click', async () => {
      if (!currentDetail) return;
      const res = await snekbox.invokeData(() => window.api.clearSiteCache(currentDetail.site.name));
      if (res) snekbox.toast(`Đã dọn ${res.removedFiles} mục cache.`, 'success');
    });
    document.querySelector('#pd-backup-btn')?.addEventListener('click', () => switchTab('backup'));
    document.querySelector('#pd-deploy-btn')?.addEventListener('click', () => {
      if (currentDetail && snekbox.state.current?.vipActive) snekbox.modules.deploy?.openForSite(currentDetail.site.name);
      else snekbox.toast('Cần kích hoạt Key VIP trong Cài đặt.', 'warning');
    });
    document.querySelector('#pd-save-meta')?.addEventListener('click', async () => {
      if (!currentDetail) return;
      await snekbox.mutate(() => window.api.setSite({
        name: currentDetail.site.name,
        tag: document.querySelector('#pd-note-tag').value.trim(),
        color: document.querySelector('#pd-note-color').value,
        note: document.querySelector('#pd-note-text').value
      }), 'Đã lưu ghi chú dự án.');
    });
    document.querySelector('#pd-save-env')?.addEventListener('click', async () => {
      if (!currentDetail) return;
      const res = await snekbox.invokeData(() => window.api.projectEnvWrite(currentDetail.site.name, document.querySelector('#pd-env-editor').value));
      if (res) snekbox.toast('Đã lưu .env (tự động sao lưu .env.bak).', 'success');
    });
    document.querySelector('#pd-open-nasani')?.addEventListener('click', () => {
      if (currentDetail) snekbox.modules.nasani?.openForSite(currentDetail.site.name);
    });
    document.querySelector('#pd-rename-btn')?.addEventListener('click', () => {
      if (!currentDetail) return;
      snekbox.modal.promptText({
        title: `Đổi tên ${currentDetail.site.name}`,
        label: 'Tên dự án mới',
        defaultValue: currentDetail.site.name,
        confirmLabel: 'Đổi tên',
        onSubmit: async newName => {
          const res = await snekbox.mutate(() => window.api.projectRename({ oldName: currentDetail.site.name, newName, renameFolder: false }), `Đã đổi tên thành ${newName}.`);
          if (res?.newName) open(res.newName, activeTab);
        }
      });
    });
  }

  snekbox.modules.projectDetail = { init, open, switchTab };
})();
