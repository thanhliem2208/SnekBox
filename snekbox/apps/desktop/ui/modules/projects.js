(() => {
  const snekbox = window.SnekBox;
  let signature = '';
  let currentScope = 'all';
  let wsSiteName = '';
  let wsSessionId = '';
  let wsLastEnv = null;

  function switchScope(scope) {
    currentScope = scope || 'all';
    document.querySelectorAll('[data-site-scope]').forEach(btn => {
      const active = btn.dataset.siteScope === currentScope;
      btn.classList.toggle('sub-tab--active', active);
      btn.setAttribute('aria-selected', String(active));
    });
    applyFilters();
  }

  function updateBulkBar() {
    const bar = document.querySelector('#sites-bulk-bar');
    const count = snekbox.state.selectedProjectNames.size;
    if (!bar) return;
    bar.hidden = count === 0;
    document.querySelector('#sites-bulk-count').textContent = `Đã chọn ${count} dự án`;
  }

  function siteWebsiteUrl(site, settings) {
    const port = site.https ? settings.apacheSslPort : settings.apachePort;
    const portSuffix = port === (site.https ? 443 : 80) ? '' : `:${port}`;
    return `${site.https ? 'https' : 'http'}://${site.host}${portSuffix}`;
  }

  function buildSiteMenuItems(site, data) {
    const url = siteWebsiteUrl(site, data.settings);
    const items = [
      { label: 'Bắt đầu làm việc', hint: 'PHP Env', action: () => openWorkspaceLaunch(site.name) },
      { label: 'Mở trang chi tiết', hint: 'Tab', action: () => snekbox.modules.projectDetail?.open(site.name) },
      { label: 'Mở website ↗', action: () => snekbox.openSiteWebsite(site.name) }
    ];
    const openItems = [];
    if (site.adminPath) {
      openItems.push({ label: 'Mở trang Admin ↗', action: () => snekbox.openSiteWebsite(site.name, true) });
    }
    openItems.push(
      { label: 'Mở Web + Editor', action: () => { snekbox.openSiteWebsite(site.name); snekbox.request(() => window.api.openEditor(site.name)); } },
      { label: 'Copy domain', action: () => navigator.clipboard?.writeText(url).then(() => snekbox.toast(`Đã sao chép ${url}`, 'success')) },
      { label: 'Mở thư mục', action: () => snekbox.request(() => window.api.openSite(site.name)) },
      { label: 'Mở Terminal tích hợp', action: () => snekbox.modules.terminal?.openForSite(site.name) },
      { label: 'Mở Terminal ngoài', action: () => snekbox.request(() => window.api.openTerminal(site.name)) }
    );
    if (site.dbName) {
      openItems.push({ label: `phpMyAdmin (${site.dbName})`, action: () => snekbox.request(() => window.api.openUrl(`http://localhost:${data.settings.apachePort}/phpmyadmin/index.php?route=/database/structure&db=${encodeURIComponent(site.dbName)}`)) });
    }
    const maintenanceItems = [
      { label: 'Chỉnh sửa .env', action: () => snekbox.modules.projectDetail?.open(site.name, 'env') },
      { label: 'Xóa cache & thumbs', action: async () => {
        const res = await snekbox.invokeData(() => window.api.clearSiteCache(site.name));
        if (res) snekbox.toast(`Đã dọn ${res.removedFiles} mục cache của ${site.name}.`, 'success');
      } }
    ];
    const backupItems = [
      { label: 'Nhân bản dự án (kèm DB)', action: () => {
        snekbox.modal.promptText({
          title: `Nhân bản ${site.name}`,
          label: 'Tên dự án mới',
          defaultValue: `${site.name}_copy`,
          confirmLabel: 'Nhân bản',
          onSubmit: async newName => {
            await snekbox.mutate(() => window.api.projectClone({ sourceName: site.name, targetName: newName, cloneDb: Boolean(site.dbName), speedMode: 'turbo' }), `Đã nhân bản thành ${newName}.`);
          }
        });
      } },
      { label: 'Backup dự án', action: async () => {
        const res = await snekbox.invokeData(() => window.api.backupCreate({ name: site.name, type: site.dbName ? 'full' : 'source' }));
        if (res) snekbox.toast(`Đã tạo backup ${res.file}.`, 'success');
      } }
    ];
    if (data.vipActive) {
      backupItems.push({ label: 'Deploy lên Hosting', action: () => snekbox.modules.deploy?.openForSite(site.name) });
    }
    if (site.type === 'nasani') {
      maintenanceItems.push({ label: 'Kiểm tra NASANI Tools', action: () => snekbox.modules.nasani?.openForSite(site.name) });
    }
    const managementItems = [
      { label: site.enabled !== false ? 'Tắt dự án' : 'Bật dự án', action: () => snekbox.mutate(() => window.api.setSite({ name: site.name, enabled: site.enabled === false }), site.enabled !== false ? `Đã tắt ${site.name}.` : `Đã bật ${site.name}.`) },
      { label: 'Đổi tên dự án', action: () => {
        snekbox.modal.promptText({
          title: `Đổi tên ${site.name}`,
          label: 'Tên site/domain mới',
          defaultValue: site.name,
          confirmLabel: 'Đổi tên',
          onSubmit: async newName => {
            await snekbox.mutate(() => window.api.projectRename({ oldName: site.name, newName, renameFolder: false }), `Đã đổi tên thành ${newName}.`);
          }
        });
      } },
      { label: site.archived ? 'Bỏ lưu trữ' : 'Lưu trữ dự án', action: () => snekbox.mutate(() => window.api.setSite({ name: site.name, archived: !site.archived }), site.archived ? 'Đã bỏ lưu trữ.' : 'Đã lưu trữ dự án.') },
      { label: 'Đổi thư mục nguồn…', action: async () => {
        const picked = await snekbox.invokeData(() => window.api.pickFolder());
        if (picked) await snekbox.mutate(() => window.api.setSite({ name: site.name, path: picked.path }), `Đã đổi đường dẫn cho ${site.name}.`);
      } }
    ];
    if (site.pathOverride) {
      managementItems.push({ label: 'Gỡ khỏi danh sách', danger: true, action: () => snekbox.mutate(() => window.api.removeSite(site.name), `Đã gỡ ${site.name}.`) });
    }
    items.push(
      { separator: true },
      { label: 'Mở bằng…', children: openItems },
      { label: 'Cấu hình & bảo trì', children: maintenanceItems },
      { label: 'Backup & triển khai', children: backupItems },
      { label: 'Quản lý dự án', children: managementItems }
    );
    return items;
  }

  function applyFilters() {
    const scope = currentScope;
    const typeFilter = document.querySelector('#site-filter-type')?.value || 'all';
    const phpFilter = document.querySelector('#site-filter-php')?.value || 'all';
    const query = snekbox.searchText(document.querySelector('#site-search')?.value || '');
    const list = document.querySelector('#site-list');
    if (!list) return;
    let visible = 0;
    for (const row of list.children) {
      const archived = row.dataset.archived === 'true';
      let ok = true;
      if (scope === 'archived') ok = archived;
      else if (archived) ok = false;
      if (ok && scope === 'pinned') ok = snekbox.state.pinnedSites.has(row.dataset.name);
      if (ok && scope === 'hosts') ok = row.dataset.hostStatus !== 'ready';
      if (ok && scope === 'recent') ok = Boolean(row.dataset.lastOpened);
      if (ok && typeFilter !== 'all') ok = row.dataset.type === typeFilter;
      if (ok && phpFilter !== 'all') ok = row.dataset.php === phpFilter;
      if (ok && query) ok = (row.dataset.search || '').includes(query);
      row.hidden = !ok;
      if (ok) visible += 1;
    }
    document.querySelector('#sites-count').textContent = String(visible);
    const noMatch = visible === 0 && list.children.length > 0;
    document.querySelector('#sites-no-match').hidden = !noMatch;
    const region = document.querySelector('#sites-table-region');
    if (region) region.hidden = noMatch;
  }

  function populatePhpFilter(runtimes) {
    const select = document.querySelector('#site-filter-php');
    if (!select) return;
    const prev = select.value;
    select.replaceChildren(
      Object.assign(snekbox.makeEl('option', 'field__option', 'Mọi PHP'), { value: 'all' }),
      ...runtimes.map(rt => Object.assign(snekbox.makeEl('option', 'field__option', snekbox.phpRuntimeLabel(rt.name)), { value: rt.id, title: rt.name }))
    );
    if (prev && [...select.options].some(o => o.value === prev)) select.value = prev;
  }

  function render(data = snekbox.state.current) {
    const list = document.querySelector('#site-list');
    if (!data || !list) return;
    const sites = data.sites || [];
    const runtimes = (data.services || []).filter(item => item.kind === 'php');
    populatePhpFilter(runtimes);

    const readyCount = (data.hosts || []).filter(h => h.status === 'ready').length;
    document.querySelector('#sites-summary').textContent = `${sites.length} dự án · ${readyCount}/${sites.length} hosts`;
    document.querySelector('#sites-restart').hidden = !data.apacheNeedsRestart;
    const errEl = document.querySelector('#sites-error');
    errEl.textContent = [data.siteError, data.hostsError].filter(Boolean).join('\n');
    errEl.hidden = !errEl.textContent;
    document.querySelector('#sites-empty').hidden = Boolean(sites.length) || Boolean(data.siteError);
    document.querySelector('#sites-table-wrap').hidden = !sites.length;

    const sig = JSON.stringify([sites, runtimes.map(r => [r.id, r.name, r.installed]), data.settings.phpRuntime, data.settings.apachePort, data.settings.apacheSslPort, data.settings.httpsAllSites]);
    if (sig !== signature) {
      signature = sig;
      const defaultPhpName = runtimes.find(rt => rt.id === data.settings.phpRuntime)?.name || data.settings.phpRuntime;
      list.replaceChildren(...sites.map(site => {
        const isEnabled = site.enabled !== false;
        const row = snekbox.makeEl('tr', 'data-table__row');
        row.dataset.name = site.name;
        row.dataset.type = site.type || 'php';
        row.dataset.php = site.php || '';
        row.dataset.archived = String(Boolean(site.archived));
        row.dataset.lastOpened = site.lastOpenedAt || '';

        row.addEventListener('contextmenu', event => {
          event.preventDefault();
          snekbox.dropdown.openAt(event.clientX, event.clientY, buildSiteMenuItems(site, data));
        });

        const checkCell = snekbox.makeEl('td', 'data-table__cell data-table__column--check');
        const checkbox = document.createElement('input');
        checkbox.type = 'checkbox';
        checkbox.className = 'check-item__input';
        checkbox.checked = snekbox.state.selectedProjectNames.has(site.name);
        checkbox.setAttribute('aria-label', `Chọn ${site.name}`);
        checkbox.addEventListener('change', () => {
          if (checkbox.checked) snekbox.state.selectedProjectNames.add(site.name);
          else snekbox.state.selectedProjectNames.delete(site.name);
          updateBulkBar();
        });
        checkCell.append(checkbox);

        const nameCell = snekbox.makeEl('th', 'data-table__cell');
        nameCell.scope = 'row';
        const itemWrap = snekbox.makeEl('span', 'item-name');
        const pin = snekbox.makeEl('button', 'site-pin', snekbox.state.pinnedSites.has(site.name) ? '★' : '☆');
        pin.type = 'button';
        pin.setAttribute('aria-label', `Ghim ${site.name}`);
        pin.setAttribute('aria-pressed', String(snekbox.state.pinnedSites.has(site.name)));
        pin.addEventListener('click', () => {
          if (snekbox.state.pinnedSites.has(site.name)) snekbox.state.pinnedSites.delete(site.name);
          else snekbox.state.pinnedSites.add(site.name);
          snekbox.savePinnedSites();
          pin.textContent = snekbox.state.pinnedSites.has(site.name) ? '★' : '☆';
          pin.setAttribute('aria-pressed', String(snekbox.state.pinnedSites.has(site.name)));
          applyFilters();
        });
        const dot = snekbox.makeEl('span', `proj-dot${isEnabled ? ' proj-dot--on' : ''}`);
        dot.title = isEnabled ? 'Dự án đã bật' : 'Dự án đã tắt';
        dot.setAttribute('aria-label', dot.title);
        const mark = snekbox.makeEl('span', `item-name__mark item-name__mark--${site.type === 'nasani' ? 'server' : site.type === 'wordpress' ? 'database' : 'runtime'}`, site.name.slice(0, 2).toUpperCase());
        const stack = snekbox.makeEl('span', 'item-name__stack');
        const link = snekbox.makeEl('button', 'item-name__link', site.host);
        link.type = 'button';
        link.title = site.host;
        link.addEventListener('click', () => snekbox.modules.projectDetail?.open(site.name));
        const sub = snekbox.makeEl('span', 'item-name__sub', site.type.toUpperCase());
        sub.addEventListener('click', () => {
          const u = siteWebsiteUrl(site, data.settings);
          navigator.clipboard?.writeText(u).then(() => snekbox.toast(`Đã sao chép ${u}`, 'success'));
        });
        const metadata = snekbox.makeEl('span', 'project-row__meta');
        metadata.append(sub);
        stack.append(link, metadata);
        mark.append(dot);
        itemWrap.append(pin, mark, stack);
        if (site.tag) {
          const tag = snekbox.makeEl('span', `tag-badge${site.color ? ' tag-badge--' + site.color : ''}`, site.tag);
          metadata.append(tag);
        }
        nameCell.append(itemWrap);

        const phpCell = snekbox.makeEl('td', 'data-table__cell');
        const phpSelect = snekbox.makeEl('select', 'field field--compact');
        phpSelect.setAttribute('aria-label', `PHP cho ${site.name}`);
        phpSelect.append(Object.assign(snekbox.makeEl('option', 'field__option', `${snekbox.phpRuntimeLabel(defaultPhpName)} · mặc định`), { value: '', title: defaultPhpName }));
        runtimes.forEach(rt => {
          const opt = snekbox.makeEl('option', 'field__option', snekbox.phpRuntimeLabel(rt.name) + (rt.installed ? '' : ' · chưa cài'));
          opt.value = rt.id;
          opt.title = rt.name;
          opt.disabled = !rt.installed;
          phpSelect.append(opt);
        });
        phpSelect.value = site.phpOverride || '';
        phpSelect.addEventListener('change', async () => {
          const php = phpSelect.value;
          phpSelect.disabled = true;
          try {
            const result = await snekbox.mutate(() => window.api.setSite({ name: site.name, php }), `Đã đổi PHP cho ${site.name}.`);
            if (!result) phpSelect.value = site.phpOverride || '';
          } finally {
            phpSelect.disabled = false;
          }
        });
        phpCell.append(phpSelect);

        const dbCell = snekbox.makeEl('td', 'data-table__cell data-table__cell--secondary');
        const dbStack = snekbox.makeEl('span', 'item-name__stack');
        dbStack.append(
          snekbox.makeEl('span', 'item-name__text', site.dbName || '—'),
          snekbox.makeEl('span', 'item-name__sub', `${site.type.toUpperCase()} · ${site.group || 'root'}`)
        );
        dbCell.append(dbStack);

        const sslCell = snekbox.makeEl('td', 'data-table__cell');
        const sw = snekbox.makeEl('label', 'switch');
        const https = document.createElement('input');
        https.type = 'checkbox';
        https.className = 'switch__input';
        https.setAttribute('aria-label', `HTTPS cho ${site.name}`);
        https.checked = Boolean(site.https);
        https.disabled = Boolean(data.settings.httpsAllSites);
        https.addEventListener('change', () => snekbox.mutate(() => window.api.setSite({ name: site.name, https: https.checked }), `Đã cập nhật HTTPS cho ${site.name}.`));
        sw.append(https, snekbox.makeEl('span', 'switch__track'));
        sslCell.append(sw);

        const actCell = snekbox.makeEl('td', 'data-table__cell data-table__cell--actions');
        const workBtn = snekbox.button('Làm việc', () => openWorkspaceLaunch(site.name));
        workBtn.classList.add('button--compact', 'project-row__work');
        const webBtn = snekbox.button('↗', () => snekbox.openSiteWebsite(site.name), false, 'quiet');
        webBtn.classList.add('button--compact', 'project-row__web');
        webBtn.disabled = !isEnabled;
        webBtn.title = 'Mở website';
        webBtn.setAttribute('aria-label', `Mở website ${site.name}`);
        const moreBtn = snekbox.button('⋯', () => snekbox.dropdown.openForButton(moreBtn, buildSiteMenuItems(site, data)), false, 'quiet');
        moreBtn.classList.add('button--compact');
        moreBtn.setAttribute('aria-label', `Thêm thao tác cho ${site.name}`);
        const actions = snekbox.makeEl('div', 'project-row__actions');
        actions.append(workBtn, webBtn, moreBtn);
        actCell.append(actions);

        row.append(checkCell, nameCell, phpCell, dbCell, sslCell, actCell);
        return row;
      }));
    }

    for (const row of list.children) {
      const site = sites.find(item => item.name === row.dataset.name);
      if (!site) continue;
      const status = data.hosts?.find(h => h.host === site.host)?.status || 'missing';
      row.dataset.hostStatus = status;
      const hints = [status === 'ready' ? siteWebsiteUrl(site, data.settings) : status === 'conflict' ? 'Hosts xung đột' : 'Cần đồng bộ hosts'];
      if (site.type === 'nasani') hints.push('NASANI');
      if (site.archived) hints.push('Đã lưu trữ');
      row.dataset.search = snekbox.searchText([site.name, site.host, site.directory, site.dbName, site.tag, site.type, site.php, site.group].filter(Boolean).join(' '));
      const sub = row.querySelector('.item-name__sub');
      if (sub) {
        sub.textContent = hints.join(' · ');
        sub.title = site.directory;
        sub.classList.toggle('item-name__sub--warning', status !== 'ready');
      }
    }
    applyFilters();
    updateBulkBar();
  }

  function readWorkspacePrefs() {
    return {
      openEditor: Boolean(document.querySelector('#ws-opt-editor')?.checked),
      openTerminal: Boolean(document.querySelector('#ws-opt-terminal')?.checked),
      terminalMode: document.querySelector('#ws-opt-terminal-mode')?.value === 'external' ? 'external' : 'integrated',
      openUrl: Boolean(document.querySelector('#ws-opt-url')?.checked),
      openAdmin: Boolean(document.querySelector('#ws-opt-admin')?.checked),
      startDatabase: Boolean(document.querySelector('#ws-opt-db')?.checked)
    };
  }

  function applyWorkspacePrefs(prefs) {
    if (!prefs) return;
    document.querySelector('#ws-opt-editor').checked = prefs.openEditor !== false;
    document.querySelector('#ws-opt-terminal').checked = prefs.openTerminal !== false;
    document.querySelector('#ws-opt-terminal-mode').value = prefs.terminalMode === 'external' ? 'external' : 'integrated';
    document.querySelector('#ws-opt-url').checked = prefs.openUrl !== false;
    document.querySelector('#ws-opt-admin').checked = Boolean(prefs.openAdmin);
    document.querySelector('#ws-opt-db').checked = prefs.startDatabase !== false;
  }

  function renderWorkspaceEnv(report) {
    wsLastEnv = report;
    const statusEl = document.querySelector('#ws-env-status');
    const summaryEl = document.querySelector('#ws-env-summary');
    const notesEl = document.querySelector('#ws-env-notes');
    const issuesEl = document.querySelector('#ws-env-issues');
    const unknownsEl = document.querySelector('#ws-env-unknowns');
    const remediesEl = document.querySelector('#ws-env-remedies');
    const badgeEl = document.querySelector('#ws-launch-php-badge');
    if (!report || !statusEl) return;

    badgeEl.textContent = `${report.currentRuntime?.name || report.sitePhp}${report.currentRuntime?.version ? ` (${report.currentRuntime.version})` : ''}`;
    statusEl.className = `status ${report.ok ? 'status--running' : 'status--warning'}`;
    statusEl.textContent = report.ok ? 'Tương thích' : `${report.issues?.length || 0} vấn đề`;
    summaryEl.textContent = `${report.cliCheck?.detail || ''} ${report.composerCheckMode === 'composer_readonly' ? '(Đã đối chiếu bằng Composer check-platform-reqs)' : ''}`.trim();

    if (report.composerNotes?.length) {
      notesEl.hidden = false;
      notesEl.replaceChildren(...report.composerNotes.map(n => snekbox.makeEl('span', 'ws-env-notes__item', n)));
    } else {
      notesEl.hidden = true;
      notesEl.replaceChildren();
    }

    issuesEl.replaceChildren(...(report.issues || []).map(issue => {
      const box = snekbox.makeEl('div', 'validator-item validator-item--warn');
      const title = snekbox.makeEl('strong', 'validator-item__title', `${issue.source}${issue.packageVersion ? ` (${issue.packageVersion})` : ''} · ${issue.requirement}`);
      const detail = snekbox.makeEl('p', 'validator-item__detail', issue.message);
      box.append(title, detail);
      if (issue.kind === 'extension' && issue.canEnableInIni) {
        const affected = report.sharedIniImpact || [];
        const btn = snekbox.button(`Bật ext-${issue.extension} cho ${report.sitePhp}`, () => {
          const affectedText = affected.length
            ? `File php.ini của ${report.sitePhp} đang dùng chung với: ${affected.join(', ')}. Các dự án này cũng sẽ chịu ảnh hưởng.`
            : `Sẽ bật extension=${issue.extension} trong php.ini của ${report.sitePhp} (chỉ ảnh hưởng dự án này).`;
          snekbox.modal.confirmAction({
            title: `Xác nhận sửa php.ini (${report.sitePhp})`,
            description: `${affectedText} Bạn có chắc muốn bật ext-${issue.extension}?`,
            confirmLabel: 'Xác nhận bật',
            onConfirm: async () => {
              const updated = await snekbox.invokeData(() => window.api.projectPhpEnvEnableExt({
                name: report.siteName,
                phpId: report.sitePhp,
                extension: issue.extension,
                confirmed: true
              }));
              if (updated) {
                renderWorkspaceEnv(updated);
                snekbox.toast(`Đã bật ext-${issue.extension} cho ${report.sitePhp}.`, 'success');
              }
            }
          });
        }, false, 'primary');
        box.append(btn);
      }
      return box;
    }));

    if (report.unknowns?.length) {
      unknownsEl.hidden = false;
      unknownsEl.replaceChildren(...report.unknowns.map(u => snekbox.makeEl('span', 'ws-env-unknowns__item', `Chưa xác định: ${u}`)));
    } else {
      unknownsEl.hidden = true;
      unknownsEl.replaceChildren();
    }

    const remedyNodes = [];
    for (const rt of (report.compatibleRuntimes || [])) {
      if (rt.current) continue;
      const label = rt.fullyCompatible
        ? `Chuyển riêng site sang ${rt.name} (${rt.version}) · Đủ ext`
        : `Chuyển riêng site sang ${rt.name} (${rt.version}) · Thiếu ${rt.missingExtensions.join(', ')}`;
      remedyNodes.push(snekbox.button(label, async () => {
        await snekbox.mutate(() => window.api.setSite({ name: report.siteName, php: rt.id }), `Đã chuyển riêng ${report.siteName} sang ${rt.name}.`);
        await refreshWorkspaceEnv();
      }, false, rt.fullyCompatible ? 'primary' : ''));
    }
    remediesEl.replaceChildren(...remedyNodes);
    document.querySelector('#ws-launch-skip-env').hidden = Boolean(report.ok);
  }

  async function refreshWorkspaceEnv() {
    if (!wsSiteName) return;
    const statusEl = document.querySelector('#ws-env-status');
    statusEl.className = 'status';
    statusEl.textContent = 'Đang kiểm tra…';
    const report = await snekbox.invokeData(() => window.api.projectPhpEnvInspect(wsSiteName));
    if (report) renderWorkspaceEnv(report);
  }

  function renderWorkspaceSteps(result) {
    const panel = document.querySelector('#ws-steps-panel');
    const list = document.querySelector('#ws-steps-list');
    const errBox = document.querySelector('#ws-error-box');
    const retryBtn = document.querySelector('#ws-launch-retry');
    const runBtn = document.querySelector('#ws-launch-run');
    if (!panel || !result) return;
    panel.hidden = false;
    list.replaceChildren(...(result.steps || []).map(st => {
      const cls = st.status === 'done'
        ? 'ws-step ws-step--done'
        : st.status === 'failed'
          ? 'ws-step ws-step--failed'
          : 'ws-step';
      const row = snekbox.makeEl('div', cls);
      row.append(
        snekbox.makeEl('span', 'ws-step__name', st.label),
        snekbox.makeEl('span', 'ws-step__detail', st.status === 'done' ? (st.detail || 'Xong') : st.status === 'failed' ? 'Lỗi' : 'Chờ')
      );
      return row;
    }));
    const failedStep = (result.steps || []).find(s => s.status === 'failed');
    if (failedStep) {
      wsSessionId = result.sessionId;
      retryBtn.hidden = false;
      runBtn.hidden = true;
      errBox.hidden = false;
      const msg = snekbox.makeEl('span', 'ws-error-box__msg', `${failedStep.label}: ${failedStep.error}`);
      const actions = snekbox.makeEl('div', 'ws-error-box__actions');
      if (failedStep.remediation?.busyPorts?.length) {
        const bp = failedStep.remediation.busyPorts.map(p => `cổng ${p.port} (PID ${p.pid || '?'})`).join(', ');
        actions.append(snekbox.makeEl('span', 'tag-badge tag-badge--danger', `Đang bận: ${bp}`));
        actions.append(snekbox.button('Mở Dịch vụ xử lý cổng', () => {
          document.querySelector('#workspace-launch-dialog').close();
          snekbox.showView('services');
        }, false, ''));
      }
      if (failedStep.remediation?.type === 'php_env' && failedStep.remediation.envReport) {
        renderWorkspaceEnv(failedStep.remediation.envReport);
      }
      errBox.replaceChildren(msg, actions);
    } else {
      errBox.hidden = true;
      errBox.replaceChildren();
      retryBtn.hidden = true;
      runBtn.hidden = false;
      if (result.status === 'done') {
        wsSessionId = '';
        for (const act of (result.uiActions || [])) {
          if (act.type === 'open_integrated_terminal') {
            snekbox.modules.terminal?.openForSite(act.siteName);
          }
        }
        snekbox.toast(`Đã sẵn sàng làm việc với ${wsSiteName}.`, 'success');
      }
    }
  }

  async function executeWorkspaceLaunch({ resume = false, skipEnvCheck = false } = {}) {
    if (!wsSiteName) return;
    const prefs = readWorkspacePrefs();
    const res = await snekbox.invokeData(() => window.api.projectWorkspaceStart({
      name: wsSiteName,
      prefs,
      sessionId: resume ? wsSessionId : '',
      skipEnvCheck
    }));
    if (res) {
      renderWorkspaceSteps(res);
    }
  }

  async function openWorkspaceLaunch(siteName) {
    wsSiteName = siteName;
    wsSessionId = '';
    const dialog = document.querySelector('#workspace-launch-dialog');
    if (!dialog) return;
    document.querySelector('#ws-launch-title').textContent = `Bắt đầu làm việc: ${siteName}`;
    document.querySelector('#ws-steps-panel').hidden = true;
    document.querySelector('#ws-launch-retry').hidden = true;
    document.querySelector('#ws-launch-run').hidden = false;
    document.querySelector('#ws-error-box').hidden = true;
    const prefs = await snekbox.invokeData(() => window.api.projectWorkspacePrefsGet(siteName));
    if (prefs) applyWorkspacePrefs(prefs);
    const close = () => {
      if (wsSessionId) window.api.projectWorkspaceReset(wsSessionId).catch(() => {});
      wsSessionId = '';
      dialog.close();
    };
    document.querySelector('#ws-launch-close').onclick = close;
    document.querySelector('#ws-launch-cancel').onclick = close;
    document.querySelector('#ws-env-refresh').onclick = refreshWorkspaceEnv;
    document.querySelector('#ws-launch-run').onclick = () => executeWorkspaceLaunch({ resume: false, skipEnvCheck: false });
    document.querySelector('#ws-launch-retry').onclick = () => executeWorkspaceLaunch({ resume: true, skipEnvCheck: false });
    document.querySelector('#ws-launch-skip-env').onclick = () => executeWorkspaceLaunch({ resume: Boolean(wsSessionId), skipEnvCheck: true });
    dialog.showModal();
    await refreshWorkspaceEnv();
  }

  function openCreateDialog(zipPathPreset = '') {
    const dialog = document.querySelector('#site-create-dialog');
    const sourceSel = document.querySelector('#site-create-source');
    const sites = snekbox.state.current?.sites || [];
    sourceSel.replaceChildren(...sites.map(s => Object.assign(snekbox.makeEl('option', 'field__option', s.name), { value: s.name })));
    if (zipPathPreset) {
      document.querySelector('#site-create-mode').value = 'zip';
      document.querySelector('#site-zip-label').textContent = zipPathPreset;
      dialog.dataset.zipPath = zipPathPreset;
    }
    const syncRows = () => {
      const mode = document.querySelector('#site-create-mode').value;
      document.querySelector('#site-existing-row').hidden = mode !== 'existing';
      document.querySelector('#site-parent-row').hidden = mode === 'existing';
      document.querySelector('#site-clone-row').hidden = mode !== 'clone';
      document.querySelector('#site-zip-row').hidden = mode !== 'zip';
    };
    document.querySelector('#site-create-mode').onchange = syncRows;
    syncRows();
    dialog.showModal();
  }

  function init() {
    document.querySelector('#sites-clear-filters')?.addEventListener('click', () => {
      document.querySelector('#site-search').value = '';
      document.querySelector('#site-filter-type').value = 'all';
      document.querySelector('#site-filter-php').value = 'all';
      switchScope('all');
      document.querySelector('#site-search').focus();
    });
    document.querySelector('#open-www')?.addEventListener('click', () => snekbox.request(() => window.api.openPath('www')));
    document.querySelector('#trust-ca')?.addEventListener('click', () => snekbox.mutate(() => window.api.trustCA(), 'Đã cài CA tin cậy.'));
    document.querySelector('#restart-apache')?.addEventListener('click', () => snekbox.mutate(() => window.api.restart('apache'), 'Đã khởi động lại Apache.'));
    document.querySelector('#sync-hosts')?.addEventListener('click', () => snekbox.mutate(() => window.api.syncHosts(), 'Đã đồng bộ file hosts.'));
    document.querySelector('#open-create-site')?.addEventListener('click', () => openCreateDialog());
    document.querySelector('#open-scaffold-site')?.addEventListener('click', () => snekbox.modules.scaffold?.open());
    document.querySelector('#sites-empty-create')?.addEventListener('click', () => openCreateDialog());
    document.querySelector('#sites-empty-scaffold')?.addEventListener('click', () => snekbox.modules.scaffold?.open());
    document.querySelectorAll('[data-site-scope]').forEach(btn => {
      btn.addEventListener('click', () => switchScope(btn.dataset.siteScope));
    });
    document.querySelector('#site-filter-type')?.addEventListener('change', applyFilters);
    document.querySelector('#site-filter-php')?.addEventListener('change', applyFilters);
    document.querySelector('#site-search')?.addEventListener('input', applyFilters);

    document.querySelector('#site-select-all')?.addEventListener('change', event => {
      const checked = event.target.checked;
      for (const row of document.querySelector('#site-list').children) {
        if (row.hidden) continue;
        const cb = row.querySelector('.check-item__input');
        if (cb) cb.checked = checked;
        if (checked) snekbox.state.selectedProjectNames.add(row.dataset.name);
        else snekbox.state.selectedProjectNames.delete(row.dataset.name);
      }
      updateBulkBar();
    });

    const runBulk = async (action, label) => {
      const names = [...snekbox.state.selectedProjectNames];
      if (!names.length) return;
      await snekbox.mutate(() => window.api.projectBulkAction({ names, action }), label);
      snekbox.state.selectedProjectNames.clear();
      updateBulkBar();
    };
    document.querySelector('#bulk-nasani-scan')?.addEventListener('click', () => {
      const names = [...snekbox.state.selectedProjectNames];
      if (!names.length) return;
      snekbox.modules.nasani?.openBatchForSites(names);
    });
    document.querySelector('#bulk-clear-cache')?.addEventListener('click', () => runBulk('clearCache', 'Đã xóa cache hàng loạt.'));
    document.querySelector('#bulk-enable')?.addEventListener('click', () => runBulk('enable', 'Đã bật các dự án đã chọn.'));
    document.querySelector('#bulk-disable')?.addEventListener('click', () => runBulk('disable', 'Đã tắt các dự án đã chọn.'));
    document.querySelector('#bulk-archive')?.addEventListener('click', () => runBulk('archive', 'Đã lưu trữ các dự án đã chọn.'));
    document.querySelector('#bulk-clear-sel')?.addEventListener('click', () => {
      snekbox.state.selectedProjectNames.clear();
      document.querySelectorAll('#site-list .check-item__input').forEach(cb => { cb.checked = false; });
      updateBulkBar();
    });

    const viewEl = document.querySelector('#view-sites');
    if (viewEl) {
      viewEl.addEventListener('dragover', event => { event.preventDefault(); viewEl.classList.add('drop-zone--active'); });
      viewEl.addEventListener('dragleave', () => viewEl.classList.remove('drop-zone--active'));
      viewEl.addEventListener('drop', event => {
        event.preventDefault();
        viewEl.classList.remove('drop-zone--active');
        const file = [...(event.dataTransfer?.files || [])].find(f => f.name.toLowerCase().endsWith('.zip'));
        if (file?.path) openCreateDialog(file.path);
      });
    }

    document.querySelector('#site-create-cancel')?.addEventListener('click', () => document.querySelector('#site-create-dialog')?.close());
    document.querySelector('#site-pick-zip')?.addEventListener('click', async () => {
      const zip = await snekbox.invokeData(() => window.api.pickZip());
      if (zip) {
        document.querySelector('#site-create-dialog').dataset.zipPath = zip;
        document.querySelector('#site-zip-label').textContent = zip;
      }
    });
    document.querySelector('#site-pick-existing')?.addEventListener('click', async () => {
      const picked = await snekbox.invokeData(() => window.api.pickFolder());
      if (picked) {
        document.querySelector('#site-create-existing-path').value = picked.relative || picked.path;
        if (!document.querySelector('#site-create-name').value) document.querySelector('#site-create-name').value = picked.suggestedName || '';
      }
    });
    document.querySelector('#site-pick-parent')?.addEventListener('click', async () => {
      const picked = await snekbox.invokeData(() => window.api.pickFolder());
      if (picked) document.querySelector('#site-create-parent-path').value = picked.relative || picked.path;
    });
    document.querySelector('#site-create-form')?.addEventListener('submit', async event => {
      event.preventDefault();
      const dialog = document.querySelector('#site-create-dialog');
      const mode = document.querySelector('#site-create-mode').value;
      const name = document.querySelector('#site-create-name').value.trim().toLowerCase();
      const payload = { name };
      if (mode === 'public') payload.template = 'public';
      if (mode === 'existing') payload.existingPath = document.querySelector('#site-create-existing-path').value.trim();
      if (mode === 'clone') payload.sourceSite = document.querySelector('#site-create-source').value;
      if (mode === 'zip') payload.zipPath = dialog.dataset.zipPath || '';
      if (mode !== 'existing') payload.parentPath = document.querySelector('#site-create-parent-path').value.trim();
      dialog.close();
      await snekbox.mutate(() => window.api.createSite(payload), `Đã tạo dự án ${name}.`);
      if (document.querySelector('#site-create-autosync').checked) {
        await snekbox.mutate(() => window.api.syncHosts(), 'Đã đồng bộ file hosts.');
      }
    });
  }

  snekbox.modules.projects = { init, render, openCreateDialog, openWorkspaceLaunch, applyFilters };
})();
