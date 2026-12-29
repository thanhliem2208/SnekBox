(() => {
  const snekbox = window.SnekBox;
  const GROUP_PREF_KEY = 'snekbox:db-group-prefix';
  const EXPANDED_GROUPS_KEY = 'snekbox:db-expanded-groups';
  let lastReplacePreview = null;
  let databaseLoad = 0;
  let groupByPrefix = true;
  let expandedGroups = new Set();
  let hasSavedExpandedState = false;
  let lastGroupKeys = [];

  function loadGroupingPrefs() {
    groupByPrefix = true;
    expandedGroups = new Set();
    hasSavedExpandedState = false;
    try {
      const savedGroup = localStorage.getItem(GROUP_PREF_KEY);
      if (savedGroup === 'false') groupByPrefix = false;
      else if (savedGroup === 'true') groupByPrefix = true;
      const savedExpanded = localStorage.getItem(EXPANDED_GROUPS_KEY);
      if (savedExpanded !== null) {
        const parsed = JSON.parse(savedExpanded);
        if (Array.isArray(parsed)) {
          expandedGroups = new Set(parsed.filter(item => typeof item === 'string'));
          hasSavedExpandedState = true;
        }
      }
    } catch {}
  }

  function saveGroupPref() {
    try {
      localStorage.setItem(GROUP_PREF_KEY, String(groupByPrefix));
    } catch {}
  }

  function saveExpandedGroups() {
    try {
      localStorage.setItem(EXPANDED_GROUPS_KEY, JSON.stringify([...expandedGroups]));
    } catch {}
  }

  function naturalCompare(a, b) {
    return String(a || '').localeCompare(String(b || ''), undefined, { numeric: true, sensitivity: 'base' });
  }

  function splitDatabasePrefix(name) {
    const raw = String(name || '');
    const idx = raw.indexOf('_');
    if (idx <= 0 || idx >= raw.length - 1) return { prefix: '', rest: raw };
    return { prefix: raw.slice(0, idx), rest: raw.slice(idx + 1) };
  }

  function groupDatabasesByPrefix(items, linksMap = {}, groupablePrefixes = null) {
    const buckets = new Map();
    const standalone = [];
    const systemItems = [];
    for (const db of (items || [])) {
      if (db.isSystem) {
        systemItems.push(db);
        continue;
      }
      const { prefix } = splitDatabasePrefix(db.name);
      if (!prefix) {
        standalone.push(db);
        continue;
      }
      const key = prefix.toLowerCase();
      if (!buckets.has(key)) buckets.set(key, { key, prefix, items: [] });
      buckets.get(key).items.push(db);
    }

    const entries = [];
    for (const bucket of buckets.values()) {
      const shouldGroup = groupablePrefixes
        ? groupablePrefixes.has(bucket.key)
        : bucket.items.length >= 2;
      if (shouldGroup) {
        bucket.items.sort((a, b) => naturalCompare(a.name, b.name));
        let totalTables = 0;
        let totalSizeBytes = 0;
        let linkedCount = 0;
        for (const db of bucket.items) {
          totalTables += Number(db.tableCount || 0);
          totalSizeBytes += Number(db.sizeBytes || 0);
          if (linksMap[db.name] && linksMap[db.name].length) linkedCount += 1;
        }
        entries.push({
          type: 'group',
          key: bucket.key,
          prefix: bucket.prefix,
          sortKey: bucket.prefix,
          items: bucket.items,
          totalTables,
          totalSizeBytes,
          linkedCount
        });
      } else {
        standalone.push(bucket.items[0]);
      }
    }

    for (const db of standalone) {
      entries.push({ type: 'item', sortKey: db.name, db });
    }

    entries.sort((a, b) => naturalCompare(a.sortKey, b.sortKey));
    const groupKeys = entries.filter(entry => entry.type === 'group').map(entry => entry.key);

    systemItems.sort((a, b) => naturalCompare(a.name, b.name));
    for (const db of systemItems) {
      entries.push({ type: 'item', sortKey: db.name, db });
    }

    return { entries, groupKeys };
  }

  function createFolderIcon() {
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('class', 'db-group-toggle__svg');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('aria-hidden', 'true');
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    path.setAttribute('class', 'db-group-toggle__path');
    path.setAttribute('d', 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z');
    svg.appendChild(path);
    return svg;
  }

  loadGroupingPrefs();

  function switchSubTab(tab) {
    document.querySelectorAll('[data-db-tab]').forEach(btn => {
      const active = btn.dataset.dbTab === tab;
      btn.classList.toggle('sub-tab--active', active);
      btn.setAttribute('aria-selected', String(active));
    });
    ['list', 'sql', 'compare', 'replace', 'history'].forEach(key => {
      const panel = document.querySelector(`#db-panel-${key}`);
      if (panel) panel.hidden = key !== tab;
    });
    if (tab === 'history') loadHistory();
  }

  function populateDbSelects(list) {
    const detailedMap = new Map((snekbox.state.databasesDetailed || []).map(item => [item.name, item]));
    const { entries } = groupDatabasesByPrefix(
      (list || []).map(name => detailedMap.get(name) || { name, isSystem: false })
    );
    ['#sql-editor-db', '#db-cmp-a', '#db-cmp-b', '#db-rep-db'].forEach(sel => {
      const el = document.querySelector(sel);
      if (!el) return;
      if (!list.length) {
        const opt = snekbox.makeEl('option', 'field__option', '-- Chưa có database --');
        opt.value = '';
        opt.disabled = true;
        opt.selected = true;
        el.replaceChildren(opt);
        return;
      }
      const prev = el.value;
      const nodes = [];
      for (const entry of entries) {
        if (entry.type === 'group') {
          const groupEl = snekbox.makeEl('optgroup', 'field__group');
          groupEl.label = `${entry.prefix} (${entry.items.length})`;
          entry.items.forEach(item => {
            const opt = snekbox.makeEl('option', 'field__option', item.name);
            opt.value = item.name;
            groupEl.append(opt);
          });
          nodes.push(groupEl);
        } else {
          const opt = snekbox.makeEl('option', 'field__option', entry.db.name);
          opt.value = entry.db.name;
          nodes.push(opt);
        }
      }
      el.replaceChildren(...nodes);
      if (list.includes(prev)) el.value = prev;
    });
  }

  function linkedProjectsMap() {
    const map = {};
    for (const site of (snekbox.state.current?.sites || [])) {
      if (!site.dbName) continue;
      if (!map[site.dbName]) map[site.dbName] = [];
      map[site.dbName].push(site.name);
    }
    return map;
  }

  function openSafeRestoreDialog(dbName, filePath) {
    const dialog = document.querySelector('#db-restore-dialog');
    const meta = document.querySelector('#db-restore-meta');
    const r1 = snekbox.makeEl('div', 'check-row');
    r1.append(snekbox.makeEl('strong', 'validator-item__title', 'Database đích (Local)'), snekbox.makeEl('code', 'inline-code', dbName));
    const r2 = snekbox.makeEl('div', 'check-row');
    r2.append(snekbox.makeEl('strong', 'validator-item__title', 'File SQL'), snekbox.makeEl('code', 'inline-code', filePath));
    meta.replaceChildren(r1, r2);
    document.querySelector('#db-restore-form').onsubmit = async event => {
      event.preventDefault();
      const backupFirst = document.querySelector('#db-restore-backup-first').checked;
      dialog.close();
      await snekbox.mutate(() => window.api.restoreDatabaseFile(dbName, filePath, backupFirst), `Đã import SQL vào ${dbName}.`);
      loadDatabases();
    };
    document.querySelector('#db-restore-cancel').onclick = () => dialog.close();
    document.querySelector('#db-restore-abort').onclick = () => dialog.close();
    dialog.showModal();
  }

  function openDropDbDialog(name) {
    const dialog = document.querySelector('#dialog-drop-db');
    document.querySelector('#drop-db-target').textContent = name;
    const input = document.querySelector('#drop-db-confirm');
    input.value = '';
    const close = () => dialog.close();
    document.querySelector('#drop-db-cancel').onclick = close;
    document.querySelector('#drop-db-close').onclick = close;
    document.querySelector('#drop-db-form').onsubmit = async event => {
      event.preventDefault();
      const confirm = input.value.trim();
      close();
      await snekbox.mutate(() => window.api.dropDatabase(name, confirm), `Đã xóa database ${name}.`);
      loadDatabases();
    };
    dialog.showModal();
  }

  function createDatabaseRow(db, links, port, groupPrefix = '') {
    const tr = snekbox.makeEl('tr', groupPrefix ? 'data-table__row db-child-row' : 'data-table__row');
    if (groupPrefix) tr.dataset.dbParent = groupPrefix.toLowerCase();
    const nameCell = snekbox.makeEl('th', 'data-table__cell');
    nameCell.scope = 'row';
    if (groupPrefix) {
      const { prefix, rest } = splitDatabasePrefix(db.name);
      const childWrap = snekbox.makeEl('span', 'db-child-name');
      const branch = snekbox.makeEl('span', 'db-child-name__branch');
      branch.setAttribute('aria-hidden', 'true');
      const textWrap = snekbox.makeEl('span', 'item-name__text db-child-name__text');
      if (prefix) {
        textWrap.append(
          snekbox.makeEl('span', 'db-child-name__prefix', `${prefix}_`),
          snekbox.makeEl('span', 'db-child-name__suffix', rest)
        );
      } else {
        textWrap.textContent = db.name;
      }
      childWrap.append(branch, textWrap);
      nameCell.append(childWrap);
    } else {
      nameCell.append(snekbox.makeEl('span', 'item-name__text', db.name));
    }

    const linkCell = snekbox.makeEl('td', 'data-table__cell');
    const projects = links[db.name] || [];
    if (projects.length) {
      projects.forEach(p => {
        const btn = snekbox.makeEl('button', 'tag-badge tag-badge--accent', p);
        btn.type = 'button';
        btn.addEventListener('click', () => snekbox.modules.projectDetail?.open(p));
        linkCell.append(btn);
      });
    } else if (db.isSystem) {
      linkCell.append(snekbox.makeEl('span', 'tag-badge', 'Hệ thống'));
    } else {
      linkCell.append(snekbox.makeEl('span', 'tag-badge tag-badge--warning', 'Chưa gắn'));
    }

    const sizeCell = snekbox.makeEl('td', 'data-table__cell');
    sizeCell.append(snekbox.makeEl('span', 'item-name__sub', `${db.tableCount} bảng · ${snekbox.formatBytes(db.sizeBytes)}`));

    const actCell = snekbox.makeEl('td', 'data-table__cell data-table__cell--actions');
    const pma = snekbox.button('phpMyAdmin', () => snekbox.request(() => window.api.openUrl(`http://127.0.0.1:${port}/phpmyadmin/index.php?route=/database/structure&db=${encodeURIComponent(db.name)}`)), false, 'quiet');
    pma.classList.add('button--compact');
    const importBtn = snekbox.button('Import', async () => {
      const sqlPath = await snekbox.invokeData(() => window.api.pickSql());
      if (sqlPath) openSafeRestoreDialog(db.name, sqlPath);
    }, false, 'quiet');
    importBtn.classList.add('button--compact');
    importBtn.setAttribute('aria-label', `Import SQL vào ${db.name}`);
    const expBtn = snekbox.button('Export', () => {
      snekbox.dropdown.openForButton(expBtn, [
        { label: 'Cấu trúc + Dữ liệu', action: () => snekbox.request(() => window.api.exportDatabase(db.name, 'both'), `Đã export ${db.name}.`) },
        { label: 'Chỉ cấu trúc (Schema)', action: () => snekbox.request(() => window.api.exportDatabase(db.name, 'schema'), `Đã export schema ${db.name}.`) },
        { label: 'Chỉ dữ liệu (Data)', action: () => snekbox.request(() => window.api.exportDatabase(db.name, 'data'), `Đã export data ${db.name}.`) }
      ]);
    }, false, 'quiet');
    expBtn.classList.add('button--compact');
    const moreBtn = snekbox.button('⋯', () => {
      const menuItems = [
        { label: 'Clone', action: () => {
          snekbox.modal.promptText({
            title: `Clone database ${db.name}`,
            label: 'Tên database mới',
            defaultValue: `${db.name}_copy`,
            confirmLabel: 'Clone',
            onSubmit: async target => {
              await snekbox.mutate(() => window.api.cloneDatabase(db.name, target), `Đã clone thành ${target}.`);
              loadDatabases();
            }
          });
        } }
      ];
      if (!db.isSystem) {
        menuItems.push({ separator: true }, { label: 'Xóa', danger: true, action: () => openDropDbDialog(db.name) });
      }
      snekbox.dropdown.openForButton(moreBtn, menuItems);
    }, false, 'quiet');
    moreBtn.classList.add('button--compact');
    moreBtn.setAttribute('aria-label', `Thêm thao tác cho ${db.name}`);
    actCell.append(pma, importBtn, expBtn, moreBtn);
    tr.append(nameCell, linkCell, sizeCell, actCell);
    return tr;
  }

  function createGroupRow(group, isExpanded, onToggle) {
    const tr = snekbox.makeEl('tr', `data-table__row db-group-row${isExpanded ? ' db-group-row--expanded' : ''}`);
    tr.dataset.dbGroup = group.key;
    tr.addEventListener('click', event => {
      if (event.target?.closest?.('.db-group-toggle, .db-group-row__action')) return;
      onToggle();
    });

    const headCell = snekbox.makeEl('th', 'data-table__cell db-group-row__head');
    headCell.scope = 'row';
    const toggleBtn = snekbox.makeEl('button', 'db-group-toggle');
    toggleBtn.type = 'button';
    toggleBtn.setAttribute('aria-expanded', String(isExpanded));
    toggleBtn.addEventListener('click', onToggle);

    const caret = snekbox.makeEl('span', 'db-group-toggle__caret', '▸');
    caret.setAttribute('aria-hidden', 'true');
    const iconWrap = snekbox.makeEl('span', 'db-group-toggle__icon');
    iconWrap.setAttribute('aria-hidden', 'true');
    if (document.createElementNS) iconWrap.append(createFolderIcon());
    const nameEl = snekbox.makeEl('span', 'db-group-toggle__name', group.prefix);
    const countEl = snekbox.makeEl('span', 'tag-badge tag-badge--accent db-group-toggle__count', `${group.items.length} DB`);
    toggleBtn.append(caret, iconWrap, nameEl, countEl);
    headCell.append(toggleBtn);

    const linkCell = snekbox.makeEl('td', 'data-table__cell db-group-row__cell');
    const linkLabel = group.linkedCount > 0 ? `${group.linkedCount}/${group.items.length} gắn dự án` : 'Chưa gắn dự án';
    linkCell.append(snekbox.makeEl('span', 'item-name__sub', linkLabel));

    const sizeCell = snekbox.makeEl('td', 'data-table__cell db-group-row__cell');
    sizeCell.append(snekbox.makeEl('span', 'item-name__sub', `${group.totalTables} bảng · ${snekbox.formatBytes(group.totalSizeBytes)}`));

    const actCell = snekbox.makeEl('td', 'data-table__cell data-table__cell--actions db-group-row__cell');
    const actionBtn = snekbox.button(isExpanded ? 'Thu gọn' : 'Mở rộng', event => {
      event?.stopPropagation?.();
      onToggle();
    }, false, 'quiet');
    actionBtn.classList.add('button--compact', 'db-group-row__action');
    actCell.append(actionBtn);

    tr.append(headCell, linkCell, sizeCell, actCell);
    return tr;
  }

  function toggleGroup(key) {
    hasSavedExpandedState = true;
    if (expandedGroups.has(key)) expandedGroups.delete(key);
    else expandedGroups.add(key);
    saveExpandedGroups();
    renderList();
  }

  function toggleAllGroups() {
    if (!lastGroupKeys.length) return;
    hasSavedExpandedState = true;
    const anyExpanded = lastGroupKeys.some(key => expandedGroups.has(key));
    if (anyExpanded) {
      expandedGroups.clear();
    } else {
      expandedGroups = new Set(lastGroupKeys);
    }
    saveExpandedGroups();
    renderList();
  }

  function renderList(emptyReason = '') {
    const tbody = document.querySelector('#database-list');
    const emptyEl = document.querySelector('#db-empty');
    const emptyText = document.querySelector('#db-empty-text');
    const tableWrap = document.querySelector('#db-table-wrap');
    const groupCheckbox = document.querySelector('#database-group-prefix');
    const toggleAllBtn = document.querySelector('#database-toggle-groups');
    const summaryEl = document.querySelector('#databases-summary');
    if (groupCheckbox) groupCheckbox.checked = groupByPrefix;
    if (!tbody) return;
    const allItems = snekbox.state.databasesDetailed || [];
    const query = (document.querySelector('#database-search')?.value || '').trim().toLowerCase();
    const orphanOnly = Boolean(document.querySelector('#database-orphan-only')?.checked);
    const links = linkedProjectsMap();
    const items = allItems.filter(db => {
      if (query && !db.name.toLowerCase().includes(query)) return false;
      if (orphanOnly && (db.isSystem || (links[db.name] && links[db.name].length))) return false;
      return true;
    });
    document.querySelector('#databases-count').textContent = String(items.length);
    const hasItems = items.length > 0;
    if (emptyEl) emptyEl.hidden = hasItems;
    if (tableWrap) tableWrap.hidden = !hasItems;
    if (!hasItems) {
      lastGroupKeys = [];
      if (toggleAllBtn) toggleAllBtn.hidden = true;
      if (summaryEl && allItems.length > 0) summaryEl.textContent = `${allItems.length} database`;
      if (emptyText) {
        if (emptyReason) emptyText.textContent = emptyReason;
        else if (allItems.length > 0 && (query || orphanOnly)) emptyText.textContent = 'Không có database phù hợp';
        else emptyText.textContent = 'Chưa có database';
      }
      tbody.replaceChildren();
      return;
    }

    const port = snekbox.state.current?.settings?.apachePort || 80;
    const rows = [];
    if (groupByPrefix) {
      const prefixCounts = new Map();
      for (const db of allItems) {
        if (db.isSystem) continue;
        const { prefix } = splitDatabasePrefix(db.name);
        if (!prefix) continue;
        const key = prefix.toLowerCase();
        prefixCounts.set(key, (prefixCounts.get(key) || 0) + 1);
      }
      const groupablePrefixes = new Set(
        [...prefixCounts.entries()].filter(([, count]) => count >= 2).map(([key]) => key)
      );
      const { entries, groupKeys } = groupDatabasesByPrefix(items, links, query ? groupablePrefixes : null);
      lastGroupKeys = groupKeys;
      if (!hasSavedExpandedState && groupKeys.length > 0 && expandedGroups.size === 0) {
        expandedGroups.add(groupKeys[groupKeys.length - 1]);
      }
      if (toggleAllBtn) {
        toggleAllBtn.hidden = groupKeys.length === 0 || Boolean(query);
        const anyExpanded = groupKeys.some(key => expandedGroups.has(key));
        toggleAllBtn.textContent = anyExpanded ? 'Thu gọn tất cả' : 'Mở tất cả';
      }
      if (summaryEl) {
        summaryEl.textContent = (groupKeys.length > 0 && !query && !orphanOnly)
          ? `${allItems.length} database · ${groupKeys.length} nhóm`
          : `${allItems.length} database`;
      }
      for (const entry of entries) {
        if (entry.type === 'group') {
          const isExpanded = Boolean(query) || expandedGroups.has(entry.key);
          rows.push(createGroupRow(entry, isExpanded, () => toggleGroup(entry.key)));
          if (isExpanded) {
            for (const db of entry.items) {
              rows.push(createDatabaseRow(db, links, port, entry.prefix));
            }
          }
        } else {
          rows.push(createDatabaseRow(entry.db, links, port, ''));
        }
      }
    } else {
      lastGroupKeys = [];
      if (toggleAllBtn) toggleAllBtn.hidden = true;
      if (summaryEl) summaryEl.textContent = `${allItems.length} database`;
      const sorted = [...items].sort((a, b) => {
        if (Boolean(a.isSystem) !== Boolean(b.isSystem)) return a.isSystem ? 1 : -1;
        return naturalCompare(a.name, b.name);
      });
      for (const db of sorted) {
        rows.push(createDatabaseRow(db, links, port, ''));
      }
    }
    tbody.replaceChildren(...rows);
  }

  function openFor(name) {
    switchSubTab('list');
    const search = document.querySelector('#database-search');
    search.value = name;
    document.querySelector('#database-orphan-only').checked = false;
    snekbox.showView('databases');
    renderList();
    search.focus();
  }

  async function loadDatabases() {
    const load = ++databaseLoad;
    const errEl = document.querySelector('#database-error');
    const summary = document.querySelector('#databases-summary');
    if (errEl) errEl.hidden = true;
    const server = snekbox.state.current?.settings?.databaseServer || 'mariadb';
    const srvLabel = document.querySelector('#database-server-value');
    if (srvLabel) srvLabel.textContent = server === 'mysql' ? 'MySQL' : 'MariaDB';

    const res = await window.api.databasesDetailed().catch(err => ({ ok: false, error: err.message }));
    if (load !== databaseLoad) return;
    if (!res?.ok) {
      if (errEl) {
        errEl.textContent = res?.error || 'Chưa kết nối được máy chủ database.';
        errEl.hidden = false;
      }
      snekbox.state.databasesDetailed = [];
      snekbox.state.databases = [];
      if (summary) summary.textContent = 'Chưa kết nối';
      document.querySelector('#databases-count').textContent = '0';
      populateDbSelects([]);
      renderList('Khởi động máy chủ database để quản lý');
      return;
    }
    snekbox.state.databasesDetailed = res.data || [];
    snekbox.state.databases = snekbox.state.databasesDetailed.map(d => d.name);
    if (summary) summary.textContent = `${snekbox.state.databases.length} database`;
    populateDbSelects(snekbox.state.databases);
    renderList();
  }

  async function loadHistory() {
    const list = document.querySelector('#db-history-list');
    const emptyEl = document.querySelector('#db-history-empty');
    if (!list) return;
    const res = await window.api.databaseHistory(40).catch(() => null);
    const items = res?.ok ? res.data : [];
    if (!items.length) {
      if (emptyEl) emptyEl.hidden = false;
      list.hidden = true;
      list.replaceChildren();
      return;
    }
    if (emptyEl) emptyEl.hidden = true;
    list.hidden = false;
    list.replaceChildren(...items.map(it => {
      const li = snekbox.makeEl('li', 'activity-item');
      const body = snekbox.makeEl('div', 'activity-item__body');
      body.append(
        snekbox.makeEl('strong', 'activity-item__title', `${it.operation.toUpperCase()} · ${it.database}`),
        snekbox.makeEl('span', 'activity-item__meta', `${it.file || it.detail || ''}${it.bytes ? ' · ' + snekbox.formatBytes(it.bytes) : ''}`)
      );
      li.append(body, snekbox.makeEl('span', 'activity-item__time', snekbox.timeAgo(it.at)));
      return li;
    }));
  }

  function init() {
    loadGroupingPrefs();
    document.querySelectorAll('[data-db-tab]').forEach(btn => {
      btn.addEventListener('click', () => switchSubTab(btn.dataset.dbTab));
    });
    document.querySelector('#database-refresh')?.addEventListener('click', loadDatabases);
    document.querySelector('#database-open-backups')?.addEventListener('click', () => snekbox.request(() => window.api.openPath('backups')));
    document.querySelector('#database-search')?.addEventListener('input', () => renderList());
    document.querySelector('#database-orphan-only')?.addEventListener('change', () => renderList());
    const groupCheckbox = document.querySelector('#database-group-prefix');
    if (groupCheckbox) {
      groupCheckbox.checked = groupByPrefix;
      groupCheckbox.addEventListener('change', () => {
        groupByPrefix = Boolean(groupCheckbox.checked);
        saveGroupPref();
        renderList();
      });
    }
    document.querySelector('#database-toggle-groups')?.addEventListener('click', toggleAllGroups);
    document.querySelector('#database-create')?.addEventListener('submit', async event => {
      event.preventDefault();
      const name = document.querySelector('#database-name').value.trim();
      if (!name) return;
      await snekbox.mutate(() => window.api.createDatabase(name), `Đã tạo database ${name}.`);
      document.querySelector('#database-name').value = '';
      loadDatabases();
    });

    document.querySelector('#sql-editor-run')?.addEventListener('click', async () => {
      const db = document.querySelector('#sql-editor-db').value;
      const sql = document.querySelector('#sql-editor-input').value.trim();
      const allowWrite = document.querySelector('#sql-editor-write').checked;
      const res = await snekbox.invokeData(() => window.api.queryDatabase(db, sql, allowWrite));
      const wrap = document.querySelector('#sql-editor-result');
      const meta = document.querySelector('#sql-editor-meta');
      if (!res) return;
      meta.textContent = `${res.rowCount} dòng · ${res.durationMs} ms${res.truncated ? ' (kết quả xem trước đã được rút gọn)' : ''}`;
      if (!res.columns.length) {
        wrap.replaceChildren(snekbox.makeEl('pre', 'console-box', res.raw || 'Đã thực thi thành công.'));
        return;
      }
      const table = snekbox.makeEl('table', 'data-table');
      const thead = snekbox.makeEl('thead', 'data-table__head');
      const hr = snekbox.makeEl('tr', 'data-table__row');
      res.columns.forEach(c => hr.append(snekbox.makeEl('th', 'data-table__column', c)));
      thead.append(hr);
      const tbody = snekbox.makeEl('tbody', 'data-table__body');
      res.rows.forEach(row => {
        const tr = snekbox.makeEl('tr', 'data-table__row');
        row.forEach(cell => tr.append(snekbox.makeEl('td', 'data-table__cell', cell)));
        tbody.append(tr);
      });
      table.append(thead, tbody);
      wrap.replaceChildren(table);
    });

    document.querySelector('#db-cmp-run')?.addEventListener('click', async () => {
      const dbA = document.querySelector('#db-cmp-a').value;
      const dbB = document.querySelector('#db-cmp-b').value;
      const res = await snekbox.invokeData(() => window.api.compareDatabases(dbA, dbB));
      const out = document.querySelector('#db-cmp-result');
      if (!res) return;
      const nodes = [];
      if (!res.onlyInA.length && !res.onlyInB.length && !res.diffs.length) {
        nodes.push(snekbox.progress.emptyState({ title: 'Hai schema hoàn toàn giống nhau', desc: `${dbA} và ${dbB} đồng bộ cấu trúc.` }));
      } else {
        if (res.onlyInA.length) {
          const card = snekbox.makeEl('div', 'validator-item validator-item--warn');
          card.append(snekbox.makeEl('strong', 'validator-item__title', `Bảng chỉ có ở ${dbA} (${res.onlyInA.length})`), snekbox.makeEl('p', 'validator-item__detail', res.onlyInA.join(', ')));
          nodes.push(card);
        }
        if (res.onlyInB.length) {
          const card = snekbox.makeEl('div', 'validator-item validator-item--warn');
          card.append(snekbox.makeEl('strong', 'validator-item__title', `Bảng chỉ có ở ${dbB} (${res.onlyInB.length})`), snekbox.makeEl('p', 'validator-item__detail', res.onlyInB.join(', ')));
          nodes.push(card);
        }
        for (const d of res.diffs) {
          const card = snekbox.makeEl('div', 'validator-item validator-item--error');
          const parts = [];
          if (d.missingInB.length) parts.push(`Thiếu ở ${dbB}: ${d.missingInB.join(', ')}`);
          if (d.missingInA.length) parts.push(`Thiếu ở ${dbA}: ${d.missingInA.join(', ')}`);
          if (d.typeDiffs.length) parts.push(`Khác kiểu: ${d.typeDiffs.map(t => t.column).join(', ')}`);
          card.append(snekbox.makeEl('strong', 'validator-item__title', `Bảng ${d.table}`), snekbox.makeEl('p', 'validator-item__detail', parts.join(' · ')));
          nodes.push(card);
        }
      }
      out.replaceChildren(...nodes);
    });

    document.querySelector('#db-rep-preview')?.addEventListener('click', async () => {
      const db = document.querySelector('#db-rep-db').value;
      const oldD = document.querySelector('#db-rep-old').value.trim();
      const newD = document.querySelector('#db-rep-new').value.trim();
      const res = await snekbox.invokeData(() => window.api.replaceDomainPreview(db, oldD, newD));
      if (!res) return;
      lastReplacePreview = { db, oldD, newD };
      document.querySelector('#db-rep-run').disabled = res.totalRows === 0;
      const out = document.querySelector('#db-rep-result');
      if (!res.matches.length) {
        out.replaceChildren(snekbox.progress.emptyState({ title: 'Không tìm thấy dòng khớp', desc: `Không có bản ghi nào chứa "${oldD}".` }));
      } else {
        out.replaceChildren(...res.matches.map(m => {
          const card = snekbox.makeEl('div', 'validator-item validator-item--warn');
          card.append(snekbox.makeEl('strong', 'validator-item__title', `${m.table}.${m.column}`), snekbox.makeEl('p', 'validator-item__detail', `${m.count} dòng khớp`));
          return card;
        }));
      }
    });

    document.querySelector('#db-rep-run')?.addEventListener('click', () => {
      if (!lastReplacePreview) return;
      const { db, oldD, newD } = lastReplacePreview;
      snekbox.modal.confirmAction({
        title: 'Thay thế domain trong database',
        description: `Sẽ tự động backup ${db} trước khi thay "${oldD}" → "${newD}". Tiếp tục?`,
        confirmLabel: 'Backup & Thay thế',
        danger: true,
        onConfirm: async () => {
          const res = await snekbox.mutate(() => window.api.replaceDomainExecute(db, oldD, newD, true), `Đã cập nhật ${db}.`);
          if (res) document.querySelector('#db-rep-run').disabled = true;
        }
      });
    });

    const viewEl = document.querySelector('#view-databases');
    if (viewEl) {
      viewEl.addEventListener('dragover', event => { event.preventDefault(); viewEl.classList.add('drop-zone--active'); });
      viewEl.addEventListener('dragleave', () => viewEl.classList.remove('drop-zone--active'));
      viewEl.addEventListener('drop', event => {
        event.preventDefault();
        viewEl.classList.remove('drop-zone--active');
        const file = [...(event.dataTransfer?.files || [])].find(f => f.name.toLowerCase().endsWith('.sql'));
        if (!file?.path) return;
        const db = snekbox.state.databases[0] || '';
        if (!db) { snekbox.toast('Hãy tạo hoặc chọn database đích trước.', 'warning'); return; }
        openSafeRestoreDialog(db, file.path);
      });
    }
  }

  snekbox.modules.database = {
    init,
    loadDatabases,
    renderList,
    openSafeRestoreDialog,
    openFor,
    populateDbSelects,
    groupDatabasesByPrefix,
    splitDatabasePrefix
  };
})();
