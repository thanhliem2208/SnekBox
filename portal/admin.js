const config = window.PORTAL_CONFIG || {};
const apiBase = String(config.apiBase || '').trim().replace(/\/+$/g, '');
const TOKEN_STORAGE_KEY = 'snekbox_portal_token';

const guestSection = document.querySelector('#admin-guest');
const forbiddenSection = document.querySelector('#admin-forbidden');
const forbiddenDesc = document.querySelector('#admin-forbidden-desc');
const appSection = document.querySelector('#admin-app');
const gateError = document.querySelector('#admin-gate-error');
const headerUser = document.querySelector('#admin-header-user');
const adminAvatar = document.querySelector('#admin-avatar');
const adminLoginLabel = document.querySelector('#admin-login-label');

const loginBtn = document.querySelector('#admin-login-btn');
const logoutBtn = document.querySelector('#admin-logout-btn');
const forbiddenLogoutBtn = document.querySelector('#admin-forbidden-logout');
const syncBtn = document.querySelector('#admin-sync-btn');
const refreshBtn = document.querySelector('#admin-refresh-btn');
const createToggleBtn = document.querySelector('#admin-create-toggle');
const createForm = document.querySelector('#admin-create-form');
const createCancelBtn = document.querySelector('#create-cancel-btn');
const createSubmitBtn = document.querySelector('#create-submit-btn');
const createLabel = document.querySelector('#create-label');
const createLogin = document.querySelector('#create-login');
const createExpires = document.querySelector('#create-expires');
const createSkipStar = document.querySelector('#create-skip-star');

const noticeEl = document.querySelector('#admin-notice');
const statTotal = document.querySelector('#stat-total');
const statActive = document.querySelector('#stat-active');
const statUnstarred = document.querySelector('#stat-unstarred');
const statRevoked = document.querySelector('#stat-revoked');
const statStars = document.querySelector('#stat-stars');
const searchInput = document.querySelector('#admin-search');
const filterSelect = document.querySelector('#admin-filter');
const tableBody = document.querySelector('#admin-table-body');
const emptyEl = document.querySelector('#admin-empty');

let allItems = [];

const AUTH_ERROR_MESSAGES = {
  invalid_state: 'Phiên xác thực OAuth không hợp lệ hoặc đã hết hạn. Vui lòng thử lại.',
  server_config: 'Máy chủ chưa cấu hình đầy đủ GitHub OAuth.',
  oauth_failed: 'Đăng nhập GitHub thất bại. Vui lòng thử lại.',
  github_user_failed: 'Không đọc được thông tin tài khoản GitHub.'
};

const STATUS_META = {
  active: { label: 'Hoạt động', cls: 'admin-badge--ok' },
  unstarred: { label: 'Bỏ Star', cls: 'admin-badge--warn' },
  expired: { label: 'Hết hạn', cls: 'admin-badge--warn' },
  revoked: { label: 'Đã thu hồi', cls: 'admin-badge--danger' }
};

function getToken() {
  try {
    return sessionStorage.getItem(TOKEN_STORAGE_KEY) || '';
  } catch {
    return '';
  }
}

function setToken(token) {
  try {
    if (token) sessionStorage.setItem(TOKEN_STORAGE_KEY, token);
    else sessionStorage.removeItem(TOKEN_STORAGE_KEY);
  } catch {
    return;
  }
}

function makeEl(tag, className, text) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text !== undefined && text !== null) el.textContent = String(text);
  return el;
}

function showNotice(message, tone = 'info') {
  if (!noticeEl) return;
  if (!message) {
    noticeEl.textContent = '';
    noticeEl.hidden = true;
    return;
  }
  noticeEl.textContent = message;
  noticeEl.className = `admin-notice admin-notice--${tone}`;
  noticeEl.hidden = false;
}

function showGateError(message) {
  if (!gateError) return;
  if (!message) {
    gateError.textContent = '';
    gateError.hidden = true;
    return;
  }
  gateError.textContent = message;
  gateError.hidden = false;
}

function formatDateTime(iso) {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '—';
  return d.toLocaleString('vi-VN');
}

function setAdminHeader(user) {
  if (!headerUser) return;
  if (!user) {
    headerUser.hidden = true;
    return;
  }
  headerUser.hidden = false;
  if (adminLoginLabel) adminLoginLabel.textContent = user.login ? `@${user.login}` : '';
  if (adminAvatar) {
    if (user.avatarUrl) {
      adminAvatar.src = user.avatarUrl;
      adminAvatar.hidden = false;
    } else {
      adminAvatar.removeAttribute('src');
      adminAvatar.hidden = true;
    }
  }
}

function showGuest() {
  if (guestSection) guestSection.hidden = false;
  if (forbiddenSection) forbiddenSection.hidden = true;
  if (appSection) appSection.hidden = true;
  setAdminHeader(null);
}

function showForbidden(user, message) {
  if (guestSection) guestSection.hidden = true;
  if (forbiddenSection) forbiddenSection.hidden = false;
  if (appSection) appSection.hidden = true;
  if (forbiddenDesc) {
    forbiddenDesc.textContent = message || (user?.login
      ? `Tài khoản @${user.login} không nằm trong danh sách quản trị viên.`
      : 'Tài khoản GitHub hiện tại không có quyền quản trị.');
  }
  setAdminHeader(user || null);
}

function showApp(user) {
  if (guestSection) guestSection.hidden = true;
  if (forbiddenSection) forbiddenSection.hidden = true;
  if (appSection) appSection.hidden = false;
  setAdminHeader(user || null);
}

async function apiRequest(path, options = {}) {
  const headers = { ...(options.headers || {}) };
  const token = getToken();
  if (token) headers.Authorization = `Bearer ${token}`;
  const res = await fetch(`${apiBase}${path}`, { ...options, headers });
  const data = await res.json().catch(() => ({}));
  return { res, data };
}

function renderStats(stats = {}) {
  if (statTotal) statTotal.textContent = String(stats.total ?? 0);
  if (statActive) statActive.textContent = String(stats.active ?? 0);
  if (statUnstarred) statUnstarred.textContent = String((stats.unstarred ?? 0) + (stats.expired ?? 0));
  if (statRevoked) statRevoked.textContent = String(stats.revoked ?? 0);
  if (statStars) statStars.textContent = stats.stargazerCount === null || stats.stargazerCount === undefined
    ? '—'
    : String(stats.stargazerCount);
}

function renderTable() {
  if (!tableBody || !emptyEl) return;
  const query = (searchInput?.value || '').trim().toLowerCase();
  const statusFilter = filterSelect?.value || 'all';

  const filtered = allItems.filter(item => {
    if (statusFilter !== 'all' && item.status !== statusFilter) return false;
    if (!query) return true;
    const hay = `${item.key || ''} ${item.githubLogin || ''} ${item.label || ''} ${item.githubId || ''}`.toLowerCase();
    return hay.includes(query);
  });

  emptyEl.hidden = filtered.length > 0;
  tableBody.replaceChildren(...filtered.map(item => {
    const tr = makeEl('tr', 'admin-table__row');

    const keyTd = makeEl('td', 'admin-table__td');
    const keyWrap = makeEl('div', 'admin-cell');
    keyWrap.append(
      makeEl('code', 'admin-key-code', item.key),
      makeEl('span', 'admin-cell__meta', item.label || '—')
    );
    keyTd.append(keyWrap);

    const userTd = makeEl('td', 'admin-table__td');
    const userWrap = makeEl('div', 'admin-cell');
    userWrap.append(makeEl('span', 'admin-cell__title', item.githubLogin ? `@${item.githubLogin}` : 'Tạo thủ công'));
    const badges = makeEl('div', 'admin-cell__tags');
    badges.append(makeEl('span', 'admin-chip', item.manual ? 'Thủ công' : 'GitHub OAuth'));
    if (item.skipStarCheck) {
      badges.append(makeEl('span', 'admin-chip', 'Bỏ qua Star'));
    } else if (item.starred === true) {
      badges.append(makeEl('span', 'admin-chip admin-chip--ok', 'Đã Star'));
    } else if (item.starred === false) {
      badges.append(makeEl('span', 'admin-chip admin-chip--warn', 'Chưa Star'));
    }
    userWrap.append(badges);
    userTd.append(userWrap);

    const statusTd = makeEl('td', 'admin-table__td');
    const meta = STATUS_META[item.status] || { label: item.status, cls: '' };
    statusTd.append(makeEl('span', `admin-badge ${meta.cls}`, meta.label));

    const timeTd = makeEl('td', 'admin-table__td');
    const timeWrap = makeEl('div', 'admin-cell');
    timeWrap.append(
      makeEl('span', 'admin-cell__meta', `Tạo: ${formatDateTime(item.createdAt)}`),
      makeEl('span', 'admin-cell__meta', `Hạn: ${item.expiresAt ? formatDateTime(item.expiresAt) : 'Không giới hạn'}`),
      makeEl('span', 'admin-cell__meta', `Verify: ${formatDateTime(item.lastVerifiedAt)}`)
    );
    timeTd.append(timeWrap);

    const actTd = makeEl('td', 'admin-table__td');
    const actions = makeEl('div', 'admin-actions');

    const copyBtn = makeEl('button', 'btn-secondary btn-secondary--sm', 'Sao chép');
    copyBtn.type = 'button';
    copyBtn.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(item.key);
        showNotice(`Đã sao chép ${item.key}.`, 'ok');
      } catch {
        window.prompt('Sao chép Key VIP:', item.key);
      }
    });
    actions.append(copyBtn);

    if (item.status === 'active') {
      const revokeBtn = makeEl('button', 'btn-secondary btn-secondary--sm admin-btn--danger', 'Thu hồi');
      revokeBtn.type = 'button';
      revokeBtn.addEventListener('click', () => handleAction('/api/admin/revoke', { key: item.key }, `Đã thu hồi ${item.key}.`));
      actions.append(revokeBtn);
    } else {
      const restoreBtn = makeEl('button', 'btn-secondary btn-secondary--sm admin-btn--ok', 'Khôi phục');
      restoreBtn.type = 'button';
      restoreBtn.addEventListener('click', () => handleAction('/api/admin/restore', { key: item.key }, `Đã khôi phục ${item.key}.`));
      actions.append(restoreBtn);
    }

    const expiryBtn = makeEl('button', 'btn-secondary btn-secondary--sm', 'Đặt hạn');
    expiryBtn.type = 'button';
    expiryBtn.addEventListener('click', () => {
      const current = item.expiresAt ? String(item.expiresAt).slice(0, 10) : '';
      const raw = window.prompt('Nhập ngày hết hạn (YYYY-MM-DD) hoặc để trống để gỡ hạn:', current);
      if (raw === null) return;
      const trimmed = raw.trim();
      const iso = trimmed ? new Date(`${trimmed}T23:59:59Z`).toISOString() : null;
      handleAction('/api/admin/set-expiry', { key: item.key, expiresAt: iso }, `Đã cập nhật hạn dùng cho ${item.key}.`);
    });
    actions.append(expiryBtn);

    const delBtn = makeEl('button', 'btn-secondary btn-secondary--sm admin-btn--danger', 'Xóa');
    delBtn.type = 'button';
    delBtn.addEventListener('click', () => {
      if (!window.confirm(`Xóa vĩnh viễn key ${item.key}?`)) return;
      handleAction('/api/admin/delete', { key: item.key }, `Đã xóa ${item.key}.`);
    });
    actions.append(delBtn);

    actTd.append(actions);
    tr.append(keyTd, userTd, statusTd, timeTd, actTd);
    return tr;
  }));
}

async function handleAction(endpoint, payload, successMessage) {
  showNotice('');
  try {
    const { res, data } = await apiRequest(endpoint, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload)
    });
    if (res.status === 401) {
      setToken('');
      showGuest();
      showGateError(data.error || 'Phiên đăng nhập đã hết hạn.');
      return;
    }
    if (!res.ok || !data.ok) {
      throw new Error(data.error || 'Thao tác thất bại.');
    }
    showNotice(successMessage, 'ok');
    await loadKeys();
  } catch (err) {
    showNotice(err.message, 'error');
  }
}

async function loadKeys() {
  try {
    const { res, data } = await apiRequest('/api/admin/keys');
    if (res.status === 401) {
      setToken('');
      showGuest();
      return;
    }
    if (res.status === 403) {
      showForbidden(data.user, data.error);
      return;
    }
    if (!res.ok || !data.ok) {
      throw new Error(data.error || 'Không tải được danh sách key.');
    }
    showApp(data.user);
    renderStats(data.stats);
    allItems = Array.isArray(data.items) ? data.items : [];
    renderTable();
  } catch (err) {
    showNotice(err.message, 'error');
  }
}

async function bootstrap() {
  if (!apiBase) {
    showGuest();
    showGateError('Chưa cấu hình apiBase trong portal/config.js.');
    if (loginBtn) loginBtn.disabled = true;
    return;
  }

  const hashParams = new URLSearchParams(window.location.hash.replace(/^#/, ''));
  const authError = hashParams.get('auth_error');
  const code = hashParams.get('code');
  if (authError || code) {
    window.history.replaceState(null, '', window.location.pathname + window.location.search);
  }

  if (authError) {
    showGuest();
    showGateError(AUTH_ERROR_MESSAGES[authError] || 'Đăng nhập GitHub không thành công.');
    return;
  }

  if (code) {
    try {
      const { res, data } = await apiRequest('/api/auth/exchange', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ code })
      });
      if (!res.ok || !data.ok || !data.token) {
        throw new Error(data.error || 'Không thể hoàn tất đăng nhập GitHub.');
      }
      setToken(data.token);
    } catch (err) {
      showGuest();
      showGateError(err.message);
      return;
    }
  }

  if (!getToken()) {
    showGuest();
    return;
  }

  await loadKeys();
}

function handleLogout() {
  setToken('');
  allItems = [];
  showNotice('');
  showGateError('');
  showGuest();
}

loginBtn?.addEventListener('click', () => {
  if (!apiBase) return;
  window.location.href = `${apiBase}/api/auth/github?return=admin`;
});

logoutBtn?.addEventListener('click', handleLogout);
forbiddenLogoutBtn?.addEventListener('click', handleLogout);
refreshBtn?.addEventListener('click', () => loadKeys());
searchInput?.addEventListener('input', renderTable);
filterSelect?.addEventListener('change', renderTable);

syncBtn?.addEventListener('click', async () => {
  syncBtn.disabled = true;
  syncBtn.textContent = 'Đang quét…';
  try {
    const { res, data } = await apiRequest('/api/admin/sync-stars', { method: 'POST' });
    if (!res.ok || !data.ok) {
      throw new Error(data.error || 'Quét Star thất bại.');
    }
    const baseMsg = typeof data.stargazerCount === 'number'
      ? `Đã kiểm tra ${data.checked} key theo ${data.stargazerCount} lượt Star. Hết hạn mới: ${data.expiredCount} key.`
      : `Đã kiểm tra ${data.checked} key. Hết hạn mới: ${data.expiredCount} key.`;
    showNotice(data.note ? `${baseMsg} ${data.note}` : baseMsg, data.expiredCount > 0 ? 'warn' : 'ok');
    await loadKeys();
  } catch (err) {
    showNotice(err.message, 'error');
  } finally {
    syncBtn.disabled = false;
    syncBtn.textContent = 'Quét Star ngay';
  }
});

createToggleBtn?.addEventListener('click', () => {
  if (!createForm) return;
  createForm.hidden = !createForm.hidden;
});

createCancelBtn?.addEventListener('click', () => {
  if (createForm) createForm.hidden = true;
});

createForm?.addEventListener('submit', async event => {
  event.preventDefault();
  if (createSubmitBtn) createSubmitBtn.disabled = true;
  try {
    const rawExp = createExpires?.value?.trim() || '';
    const expiresAt = rawExp ? new Date(rawExp).toISOString() : null;
    const { res, data } = await apiRequest('/api/admin/create', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        label: createLabel?.value?.trim() || '',
        githubLogin: createLogin?.value?.trim() || '',
        expiresAt,
        skipStarCheck: Boolean(createSkipStar?.checked)
      })
    });
    if (!res.ok || !data.ok) {
      throw new Error(data.error || 'Không tạo được key thủ công.');
    }
    createForm.reset();
    if (createSkipStar) createSkipStar.checked = true;
    createForm.hidden = true;
    showNotice(`Đã tạo key mới: ${data.key}`, 'ok');
    await loadKeys();
  } catch (err) {
    showNotice(err.message, 'error');
  } finally {
    if (createSubmitBtn) createSubmitBtn.disabled = false;
  }
});

bootstrap();
