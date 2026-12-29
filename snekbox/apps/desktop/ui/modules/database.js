(() => {
  const snekbox = window.SnekBox;
  let lastReplacePreview = null;
  let databaseLoad = 0;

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
      el.replaceChildren(...list.map(name => Object.assign(snekbox.makeEl('option', 'field__option', name), { value: name })));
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

  function renderList(emptyReason = '') {
    const tbody = document.querySelector('#database-list');
    const emptyEl = document.querySelector('#db-empty');
    const emptyText = document.querySelector('#db-empty-text');
    const tableWrap = document.querySelector('#db-table-wrap');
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
      if (emptyText) {
        if (emptyReason) emptyText.textContent = emptyReason;
        else if (allItems.length > 0 && (query || orphanOnly)) emptyText.textContent = 'Không có database phù hợp';
        else emptyText.textContent = 'Chưa có database';
      }
      tbody.replaceChildren();
      return;
    }

    const port = snekbox.state.current?.settings?.apachePort || 80;
    tbody.replaceChildren(...items.map(db => {
      const tr = snekbox.makeEl('tr', 'data-table__row');
      const nameCell = snekbox.makeEl('th', 'data-table__cell');
      nameCell.scope = 'row';
      nameCell.append(snekbox.makeEl('span', 'item-name__text', db.name));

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
    }));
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
    document.querySelectorAll('[data-db-tab]').forEach(btn => {
      btn.addEventListener('click', () => switchSubTab(btn.dataset.dbTab));
    });
    document.querySelector('#database-refresh')?.addEventListener('click', loadDatabases);
    document.querySelector('#database-open-backups')?.addEventListener('click', () => snekbox.request(() => window.api.openPath('backups')));
    document.querySelector('#database-search')?.addEventListener('input', () => renderList());
    document.querySelector('#database-orphan-only')?.addEventListener('change', () => renderList());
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

  snekbox.modules.database = { init, loadDatabases, renderList, openSafeRestoreDialog, openFor };
})();
