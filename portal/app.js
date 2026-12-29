const config = window.PORTAL_CONFIG || {};
const apiBase = String(config.apiBase || '').trim().replace(/\/+$/g, '');
const repo = String(config.repo || 'thanhliem2208/devtool').trim();
const releasesUrl = String(config.releasesUrl || `https://github.com/${repo}/releases/latest`).trim();
const TOKEN_STORAGE_KEY = 'snekbox_portal_token';

const brandVer = document.querySelector('#brand-ver');
const footerVer = document.querySelector('#footer-ver');
const downloadLink = document.querySelector('#download-link');
const downloadLabel = document.querySelector('#download-label');
const downloadSize = document.querySelector('#download-size');
const downloadRelease = document.querySelector('#download-release');
const downloadHint = document.querySelector('#download-hint');

const configWarn = document.querySelector('#auth-config-warn');
const authGuest = document.querySelector('#auth-guest');
const githubLoginBtn = document.querySelector('#github-login-btn');
const authUser = document.querySelector('#auth-user');
const ghAvatar = document.querySelector('#gh-avatar');
const ghName = document.querySelector('#gh-name');
const ghLogin = document.querySelector('#gh-login');
const githubLogoutBtn = document.querySelector('#github-logout-btn');
const portalAdminLink = document.querySelector('#portal-admin-link');

const keyForm = document.querySelector('#key-form');
const keyInput = document.querySelector('#key-label');
const issueBtn = document.querySelector('#issue-key-btn');
const keyResult = document.querySelector('#key-result');
const keyText = document.querySelector('#issued-key-text');
const keyMeta = document.querySelector('#key-meta');
const copyBtn = document.querySelector('#copy-key-btn');
const rotateBtn = document.querySelector('#rotate-key-btn');
const copyStatus = document.querySelector('#copy-status');
const keyError = document.querySelector('#key-error');

const AUTH_ERROR_MESSAGES = {
  invalid_state: 'Phiên xác thực OAuth không hợp lệ hoặc đã hết hạn. Vui lòng thử lại.',
  server_config: 'Máy chủ chưa cấu hình đầy đủ GitHub OAuth.',
  oauth_failed: 'Đăng nhập GitHub thất bại. Vui lòng thử lại.',
  github_user_failed: 'Không đọc được thông tin tài khoản GitHub.',
  star_required: 'Vui lòng Star repository trên GitHub trước khi lấy Key VIP.'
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

function showError(message) {
  if (!keyError) return;
  if (!message) {
    keyError.textContent = '';
    keyError.hidden = true;
    return;
  }
  keyError.textContent = message;
  keyError.hidden = false;
}

function formatDateTime(iso) {
  if (!iso) return '';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return '';
  return date.toLocaleString('vi-VN');
}

function formatDate(iso) {
  if (!iso) return '';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return '';
  return date.toLocaleDateString('vi-VN');
}

function applyVersionLabel(rawTag) {
  const clean = String(rawTag || '').trim();
  if (!clean) return '';
  const tag = /^v/i.test(clean) ? clean : `v${clean}`;
  if (brandVer) brandVer.textContent = tag;
  if (footerVer) footerVer.textContent = `Windows Release · ${tag}`;
  if (downloadLabel) downloadLabel.textContent = `Tải SnekBox ${tag}`;
  return tag;
}

function renderKeyRecord(record) {
  if (!keyResult || !keyText) return;
  if (!record || !record.key) {
    keyResult.hidden = true;
    keyText.textContent = '';
    if (keyMeta) {
      keyMeta.textContent = '';
      keyMeta.hidden = true;
    }
    return;
  }
  keyText.textContent = record.key;
  keyResult.hidden = false;
  if (keyMeta) {
    const created = formatDateTime(record.createdAt);
    const owner = record.githubLogin ? `@${record.githubLogin}` : '';
    const parts = [];
    if (owner) parts.push(`Gắn với ${owner}`);
    if (created) parts.push(`Cấp lúc ${created}`);
    keyMeta.textContent = parts.join(' · ');
    keyMeta.hidden = parts.length === 0;
  }
  if (copyStatus) {
    copyStatus.textContent = 'Mở SnekBox → Cài đặt → VIP & Dữ liệu → dán vào ô Key VIP và bấm Áp dụng.';
  }
}

function setGuestState() {
  if (authGuest) authGuest.hidden = false;
  if (authUser) authUser.hidden = true;
  if (portalAdminLink) portalAdminLink.hidden = true;
  if (keyForm) keyForm.hidden = true;
  renderKeyRecord(null);
}

function setSignedInState(user, keyRecord, isAdmin = false) {
  if (authGuest) authGuest.hidden = true;
  if (authUser) authUser.hidden = false;
  if (portalAdminLink) portalAdminLink.hidden = !isAdmin;
  if (ghName) ghName.textContent = user?.name || user?.login || '';
  if (ghLogin) ghLogin.textContent = user?.login ? `@${user.login}` : '';
  if (ghAvatar) {
    if (user?.avatarUrl) {
      ghAvatar.src = user.avatarUrl;
      ghAvatar.hidden = false;
    } else {
      ghAvatar.removeAttribute('src');
      ghAvatar.hidden = true;
    }
  }
  if (keyForm) keyForm.hidden = Boolean(keyRecord && keyRecord.key);
  renderKeyRecord(keyRecord);
}

async function apiRequest(path, options = {}) {
  const headers = { ...(options.headers || {}) };
  const token = getToken();
  if (token) {
    headers.Authorization = `Bearer ${token}`;
  }
  const res = await fetch(`${apiBase}${path}`, {
    ...options,
    headers
  });
  const data = await res.json().catch(() => ({}));
  return { res, data };
}

async function loadReleaseFallback() {
  try {
    const res = await fetch('version.json', { cache: 'no-store' });
    if (!res.ok) return;
    const data = await res.json();
    if (data && data.version) {
      applyVersionLabel(data.version);
    }
    if (downloadLink && data && data.downloadUrl) {
      downloadLink.href = data.downloadUrl;
    }
  } catch {
    return;
  }
}

async function loadLatestRelease() {
  if (downloadLink) {
    downloadLink.href = releasesUrl;
  }
  try {
    const res = await fetch(`https://api.github.com/repos/${repo}/releases/latest`, {
      headers: { Accept: 'application/vnd.github+json' },
      cache: 'no-store'
    });
    if (!res.ok) {
      await loadReleaseFallback();
      return;
    }
    const release = await res.json();
    const tag = String(release.tag_name || '').trim();
    if (tag) {
      applyVersionLabel(tag);
    }
    const assets = Array.isArray(release.assets) ? release.assets : [];
    const installer = assets.find(asset => /_x64-setup\.exe$/i.test(asset.name || ''))
      || assets.find(asset => /\.exe$/i.test(asset.name || ''))
      || assets.find(asset => /\.msi$/i.test(asset.name || ''));
    if (installer && installer.browser_download_url && downloadLink) {
      downloadLink.href = installer.browser_download_url;
      downloadLink.title = installer.name || '';
      if (downloadSize && typeof installer.size === 'number' && installer.size > 0) {
        downloadSize.textContent = `${(installer.size / 1048576).toFixed(1)} MB`;
        downloadSize.hidden = false;
      }
      if (downloadRelease) {
        const publishedDate = formatDate(release.published_at);
        const parts = [];
        if (installer.name) parts.push(installer.name);
        if (publishedDate) parts.push(`Cập nhật ${publishedDate}`);
        downloadRelease.textContent = parts.join(' · ');
        downloadRelease.hidden = parts.length === 0;
      }
      if (downloadHint) {
        downloadHint.hidden = true;
      }
    } else {
      if (downloadLink) {
        downloadLink.href = release.html_url || releasesUrl;
      }
      if (downloadRelease) {
        downloadRelease.hidden = true;
      }
      if (downloadHint) {
        downloadHint.textContent = 'Mở trang GitHub Releases để chọn bộ cài phù hợp.';
        downloadHint.hidden = false;
      }
    }
  } catch {
    await loadReleaseFallback();
  }
}

async function requestKey({ label = '', rotate = false } = {}) {
  showError('');
  if (issueBtn) {
    issueBtn.disabled = true;
    issueBtn.textContent = rotate ? 'Đang đổi key…' : 'Đang tạo key…';
  }
  if (rotateBtn) rotateBtn.disabled = true;

  try {
    const { res, data } = await apiRequest('/api/issue-key', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ label, rotate })
    });
    if (res.status === 401) {
      setToken('');
      setGuestState();
      throw new Error(data.error || 'Phiên đăng nhập đã hết hạn. Vui lòng đăng nhập lại.');
    }
    if (!res.ok || !data.ok || !data.key) {
      throw new Error(data.error || 'Không thể tạo Key VIP lúc này.');
    }
    if (keyForm) keyForm.hidden = true;
    renderKeyRecord(data.record || { key: data.key });
    if (copyStatus) {
      copyStatus.textContent = rotate
        ? 'Đã tạo key mới và thu hồi key cũ. Hãy dán key mới vào SnekBox.'
        : data.reused
          ? 'Đã nạp lại Key VIP đang hoạt động của tài khoản bạn.'
          : 'Mở SnekBox → Cài đặt → VIP & Dữ liệu → dán vào ô Key VIP và bấm Áp dụng.';
    }
  } catch (err) {
    showError(err.message);
  } finally {
    if (issueBtn) {
      issueBtn.disabled = false;
      issueBtn.textContent = 'Lấy Key VIP ngay';
    }
    if (rotateBtn) rotateBtn.disabled = false;
  }
}

async function bootstrapAuth() {
  if (!apiBase) {
    if (configWarn) configWarn.hidden = false;
    if (githubLoginBtn) githubLoginBtn.disabled = true;
    setGuestState();
    return;
  }
  if (configWarn) configWarn.hidden = true;

  const rawHash = window.location.hash.replace(/^#/, '');
  const hashParams = new URLSearchParams(rawHash);
  const authError = hashParams.get('auth_error');
  const code = hashParams.get('code');

  if (authError || code) {
    const cleanUrl = `${window.location.pathname}${window.location.search}#get-key`;
    window.history.replaceState(null, '', cleanUrl);
  }

  if (authError) {
    setGuestState();
    showError(AUTH_ERROR_MESSAGES[authError] || 'Đăng nhập GitHub không thành công.');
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
      setGuestState();
      showError(err.message);
      return;
    }
  }

  if (!getToken()) {
    setGuestState();
    return;
  }

  try {
    const { res, data } = await apiRequest('/api/me');
    if (!res.ok || !data.ok || !data.user) {
      setToken('');
      setGuestState();
      return;
    }
    setSignedInState(data.user, data.keyRecord || null, Boolean(data.isAdmin));
    if (data.unstarred) {
      showError('Key VIP trước đó đã hết hạn vì tài khoản đã bỏ Star repository. Hãy Star lại và bấm Lấy Key VIP ngay.');
    }
  } catch {
    setGuestState();
    showError('Không kết nối được máy chủ xác thực Key VIP.');
  }
}

githubLoginBtn?.addEventListener('click', () => {
  if (!apiBase) return;
  window.location.href = `${apiBase}/api/auth/github`;
});

githubLogoutBtn?.addEventListener('click', () => {
  setToken('');
  showError('');
  setGuestState();
});

keyForm?.addEventListener('submit', event => {
  event.preventDefault();
  requestKey({ label: keyInput ? keyInput.value.trim() : '', rotate: false });
});

rotateBtn?.addEventListener('click', () => {
  const confirmed = window.confirm('Đổi key mới sẽ thu hồi Key VIP hiện tại. Bạn có chắc muốn tiếp tục?');
  if (!confirmed) return;
  requestKey({ label: keyInput ? keyInput.value.trim() : '', rotate: true });
});

copyBtn?.addEventListener('click', async () => {
  const val = keyText ? keyText.textContent.trim() : '';
  if (!val) return;
  try {
    await navigator.clipboard.writeText(val);
    copyBtn.textContent = 'Đã chép';
    if (copyStatus) copyStatus.textContent = 'Đã sao chép Key VIP vào clipboard.';
    setTimeout(() => {
      copyBtn.textContent = 'Sao chép';
    }, 1800);
  } catch {
    if (copyStatus) copyStatus.textContent = 'Hãy bôi đen và copy Key VIP ở trên.';
  }
});

loadLatestRelease();
bootstrapAuth();
