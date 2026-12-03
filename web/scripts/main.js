// ============================================================================
// main.js · 外壳、登录门、路由与作战钟
// ============================================================================

import { api, appUrl, tokenStore } from './api.js';
import { $, toast, parseCnTime, splitDuration, errorBlock } from './ui.js';
import {
  canOpenRoute,
  loadRound,
  loadSession,
  PERM_LABEL,
  session,
} from './session.js';
import { deskView } from './views/desk.js';
import { registerView } from './views/register.js';
import { recordsView } from './views/records.js';
import { clansView } from './views/clans.js';
import { opsView } from './views/ops.js';

const ROUTES = {
  desk: deskView,
  register: registerView,
  records: recordsView,
  clans: clansView,
  ops: opsView,
};

const TITLES = {
  desk: '指挥台',
  register: '登记',
  records: '对战记录',
  clans: '部落档案',
  ops: '运营后台',
};

let shellWired = false;
let clockTimer = null;
let generation = 0;

// ------------------------------------------------------------------ 启动
boot();

async function boot() {
  wireGate();
  hydrateGateStats();

  if (tokenStore.get()) {
    const ok = await enterApp();
    if (ok) return;
    tokenStore.clear();
  }
  showGate();
}

async function enterApp() {
  try {
    await loadSession();
    await loadRound();
  } catch (error) {
    toast(error.message || '身份校验失败', 'err');
    return false;
  }

  $('#gate').hidden = true;
  $('#app').hidden = false;

  const account = session.account || {};
  $('#whoName').textContent = account.name || `身份 ${account.id ?? '—'}`;
  $('#railFoot').textContent = `ID ${account.id ?? '—'}`;

  syncNav();

  if (!shellWired) {
    wireShell();
    shellWired = true;
    window.addEventListener('hashchange', render);
  }

  startClock();
  if (!location.hash) location.hash = '#/desk';
  await render();
  return true;
}

function showGate() {
  clearInterval(clockTimer);
  $('#app').hidden = true;
  const gate = $('#gate');
  gate.hidden = false;
  hydrateGateStats();
  $('#gateOpenid')?.focus();
}

// ------------------------------------------------------------ 登录门接线
function wireGate() {
  const form = $('#gateForm');
  const errorNode = $('#gateError');
  const submit = $('#gateSubmit');

  const fail = (message) => {
    errorNode.hidden = false;
    errorNode.textContent = message;
  };
  const busy = (state) => {
    submit.disabled = state;
    submit.textContent = state ? '接入中…' : '进入作战台';
  };

  form?.addEventListener('submit', async (event) => {
    event.preventDefault();
    errorNode.hidden = true;

    const raw = $('#gateOpenid').value.trim();
    const code = $('#gateCode').value.trim();
    if (!raw) {
      fail('先填身份号');
      return;
    }
    if (!code) {
      fail('先填登录码：私聊 QQ 机器人发送「登录」获取');
      return;
    }

    busy(true);
    try {
      // 身份号 + 登录码换 token；登录码由 QQ 私聊机器人「登录」生成，一次有效
      const data = await api('/login/', { method: 'POST', body: { id: raw, code } });
      tokenStore.set(data.token);
      const ok = await enterApp();
      if (!ok) {
        tokenStore.clear();
        fail('该身份无法进入，检查后端日志');
      }
      busy(false);
    } catch (error) {
      busy(false);
      fail(error.message || '接入失败');
    }
  });

  $('#gateTokenBtn')?.addEventListener('click', async () => {
    errorNode.hidden = true;
    const token = $('#gateToken').value.trim();
    if (!token) {
      fail('先把 token 粘进来');
      return;
    }
    tokenStore.set(token);
    const ok = await enterApp();
    if (!ok) {
      tokenStore.clear();
      fail('token 无效或已过期');
    }
  });
}

async function hydrateGateStats() {
  try {
    const response = await fetch(appUrl('/health'), { headers: { accept: 'application/json' } });
    const json = await response.json();
    $('#gateRound').textContent = json?.data?.current_round ?? '—';
    $('#gateVersion').textContent = json?.data?.version ? `v${json.data.version}` : '—';
    const online = $('#gateOnline');
    online.textContent = '在线';
    online.style.color = 'var(--win)';
  } catch {
    const online = $('#gateOnline');
    online.textContent = '离线';
    online.style.color = 'var(--lose)';
  }
}

// ---------------------------------------------------------------- 外壳
function wireShell() {
  $('#whoBtn')?.addEventListener('click', toggleWhoPop);

  document.addEventListener('click', (event) => {
    const pop = $('#whoPop');
    if (!pop) return;
    if (pop.contains(event.target) || $('#whoBtn')?.contains(event.target)) return;
    pop.remove();
    $('#whoBtn')?.setAttribute('aria-expanded', 'false');
  });

  window.addEventListener('om:unauthorized', () => {
    if ($('#gate') && !$('#gate').hidden) return;
    showGate();
    toast('登录已过期，请重新接入', 'err');
  });
}

function toggleWhoPop() {
  const existing = $('#whoPop');
  if (existing) {
    existing.remove();
    $('#whoBtn')?.setAttribute('aria-expanded', 'false');
    return;
  }

  const account = session.account || {};
  const powers = Array.from(session.powers);
  const pop = document.createElement('div');
  pop.className = 'who-pop';
  pop.id = 'whoPop';
  pop.innerHTML = `
    <div class="who-pop__row"><span>身份号</span><b>${account.id ?? '—'}</b></div>
    <div class="who-pop__row"><span>昵称</span><b>${account.name || '未设置'}</b></div>
    <div class="who-pop__row"><span>绑定部落</span><b>${session.clans.length}</b></div>
    <div class="who-pop__row"><span>当前轮次</span><b>${session.round?.id ?? '—'}</b></div>
    <div class="rule"></div>
    <span class="field__label">后台权限</span>
    <div class="who-pop__powers">
      ${
        powers.length
          ? powers.map((id) => `<span class="chip chip--accent">${PERM_LABEL[id] || id}</span>`).join('')
          : '<span class="muted">普通联络员</span>'
      }
    </div>
    <button class="btn btn--ghost btn--sm btn--block" type="button" id="logoutBtn">退出登录</button>`;

  document.body.appendChild(pop);
  $('#whoBtn')?.setAttribute('aria-expanded', 'true');

  $('#logoutBtn')?.addEventListener('click', () => {
    tokenStore.clear();
    session.account = null;
    session.clans = [];
    session.powers = new Set();
    pop.remove();
    showGate();
    location.hash = '';
    toast('已退出');
  });
}

// ---------------------------------------------------------------- 作战钟
function startClock() {
  clearInterval(clockTimer);
  updateClock();
  clockTimer = setInterval(updateClock, 1000);
}

function updateClock() {
  const round = session.round;
  const clock = $('#clock');
  const timeNode = $('#clockTime');
  const labelNode = $('#clockLabel');
  if (!clock || !timeNode || !labelNode) return;

  $('#roundId').textContent = round?.id ?? '—';

  const target = parseCnTime(round?.time);
  if (!target) {
    clock.dataset.mode = 'idle';
    labelNode.textContent = '距开战';
    timeNode.textContent = '--:--:--';
    return;
  }

  if (round.lock) {
    const remain = target - Date.now();
    const parts = splitDuration(remain);
    clock.dataset.mode = remain > 0 ? 'live' : 'done';
    labelNode.textContent = remain > 0 ? '距开战' : '待开启';
    timeNode.textContent = remain > 0 ? parts.clock : '已过点';
  } else {
    const elapsed = splitDuration(Date.now() - target);
    clock.dataset.mode = 'done';
    labelNode.textContent = '已开战';
    timeNode.textContent = elapsed.days > 0 ? `${elapsed.days}天` : elapsed.clock;
  }
}

// ---------------------------------------------------------------- 路由
function parseHash() {
  const raw = location.hash.replace(/^#\/?/, '');
  const [name, query] = raw.split('?');
  return {
    name: ROUTES[name] ? name : 'desk',
    params: new URLSearchParams(query || ''),
  };
}

/** 导航项按权限显隐：没权限的入口不该出现在眼前 */
function syncNav() {
  document.querySelectorAll('.rail__item').forEach((item) => {
    const allowed = canOpenRoute(item.dataset.nav);
    item.hidden = !allowed;
    if (!allowed) item.classList.remove('is-active');
  });
}

async function render() {
  const { name, params } = parseHash();
  const view = $('#view');
  const current = ++generation;

  // 直接改地址栏也进不去：挡回指挥台
  if (!canOpenRoute(name)) {
    toast('该身份没有这个页面的访问权限', 'err');
    if (location.hash !== '#/desk') {
      location.hash = '#/desk';
      return;
    }
  }

  document.querySelectorAll('.rail__item').forEach((item) => {
    const active = item.dataset.nav === name;
    item.classList.toggle('is-active', active);
    if (active) item.setAttribute('aria-current', 'page');
    else item.removeAttribute('aria-current');
  });

  document.title = `${TITLES[name]} · 联盟作战台`;
  view.innerHTML = '';
  window.scrollTo({ top: 0 });

  const ctx = {
    alive: () => current === generation,
    params,
    name,
  };

  try {
    await ROUTES[name](view, params, ctx);
  } catch (error) {
    if (ctx.alive()) view.innerHTML = errorBlock(error);
  }

  if (ctx.alive()) view.focus({ preventScroll: true });
}

export { render };
