// ============================================================================
// views/register.js · 登记台（核心）
// 三段式：选我方部落 → 填对手标签（先看清对手是谁）→ 落子出判决
// ============================================================================

import { api, http } from '../api.js';
import {
  $,
  $$,
  chip,
  confirmDialog,
  emptyState,
  esc,
  fmtInt,
  resultWithReverse,
  resultDelta,
  stateChip,
  toast,
  verdictOf,
} from '../ui.js';
import { can, invalidateClans, loadSession, myNormalClans, PERM, session } from '../session.js';

const TAG_PATTERN = /^#[0-9A-Z]{3,12}$/;

export async function registerView(view, params, ctx) {
  const wanted = params.get('tag');
  let normal = myNormalClans();

  // 部落是刚被加进联络员名单时，登录时缓存的列表还没有它，这里补一次静默刷新
  if (wanted && !normal.some((clan) => clan.tag === wanted)) {
    try {
      await loadSession();
      normal = myNormalClans();
    } catch {
      /* 刷新失败就按现有列表继续 */
    }
  }

  const preset = normal.some((clan) => clan.tag === wanted) ? wanted : normal[0]?.tag || '';

  view.innerHTML = `
    <div class="page-head rise rise-1">
      <div>
        <h1 class="page-title">登记</h1>
        <p class="page-sub">${
          session.round ? `本轮 ${esc(session.round.id)} · ${esc(session.round.time)} 开战` : '当前无开启轮次'
        }</p>
      </div>
      <div class="page-actions">
        <a class="btn" href="#/records">本轮记录</a>
        <a class="btn" href="#/desk">回指挥台</a>
      </div>
    </div>

    <div class="reg">
      <div class="reg__main">
        <section class="panel rise rise-2">
          <header class="panel__head">
            <h2 class="panel__title">登记表单</h2>
            ${session.round ? chip(`第 ${session.round.id} 轮`, 'accent') : chip('无轮次', 'idle')}
          </header>
          <div class="panel__body">
            ${normal.length ? renderForm(normal, preset) : renderNoClan()}
          </div>
        </section>
        <div id="verdictSlot"></div>
      </div>

      <aside class="reg__side">
        <section class="panel rise rise-4">
          <header class="panel__head">
            <h2 class="panel__title">我的本轮登记</h2>
            <span class="tag" id="regMineCount">—</span>
          </header>
          <div class="panel__body panel__body--flush" id="regMine">
            <div class="panel__body"><span class="skeleton" style="display:block;height:44px"></span></div>
          </div>
        </section>
        <section class="panel rise rise-5">
          <header class="panel__head"><h2 class="panel__title">判定规则</h2></header>
          <div class="panel__body stack" style="gap:12px">
            <p class="hint"><b class="dim">本盟匹配</b>　按本轮高胜/低胜判定，赢 +1、输 −1，同时改动双方积分。</p>
            <p class="hint"><b class="dim">合作联盟</b>　对手属于合作联盟时按标签第 4 位奇偶判定，只动合作分。</p>
            <p class="hint"><b class="dim">对手冻结</b>　对手状态冻结，登记成功但不计分。</p>
            <p class="hint"><b class="dim">寄生虫</b>　命中黑名单账户，仅记录、不计分。</p>
            <p class="hint">登记必须由该部落的联络员发起；一条记录只能撤销或删除，不能改对手。</p>
          </div>
        </section>
      </aside>
    </div>`;

  if (!normal.length) return;

  wireForm(view, params, ctx);
  await refreshMine();
}

function renderNoClan() {
  return emptyState(
    '没有可登记的部落',
    '登记要求你是该部落的联络员，且部落状态为「正常」。',
    '<a class="btn btn--sm" href="#/clans">去部落档案</a>',
  );
}

function renderForm(normal, preset) {
  return `
    <form id="regForm" novalidate>
      <div class="step">
        <span class="step__no" aria-hidden="true">1</span>
        <div style="min-width:0;flex:1">
          <div class="step__title">我方部落</div>
          <div class="field">
            <label class="sr-only" for="regClan">选择部落</label>
            <select class="select" id="regClan">
              ${normal
                .map(
                  (clan) =>
                    `<option value="${esc(clan.tag)}" ${clan.tag === preset ? 'selected' : ''}>${esc(
                      clan.name || '(未命名)',
                    )} · ${esc(clan.tag)}</option>`,
                )
                .join('')}
            </select>
            <p class="hint">只能登记你担任联络员的正常部落。</p>
          </div>
        </div>
      </div>

      <div class="step">
        <span class="step__no" aria-hidden="true">2</span>
        <div style="min-width:0;flex:1">
          <div class="step__title">对手标签</div>
          <div class="field">
            <label class="sr-only" for="regOpponent">对手部落标签</label>
            <input
              class="input input--tag"
              id="regOpponent"
              inputmode="text"
              autocomplete="off"
              spellcheck="false"
              placeholder="#2Y0LUYQ8"
              aria-describedby="regOpponentHint"
            />
            <p class="hint" id="regOpponentHint">输入后自动大写、补 #、把字母 O 归一成数字 0；停手 0.4 秒会先去查一下对手状态。</p>
          </div>
          <div id="briefSlot" style="margin-top:12px"></div>
        </div>
      </div>

      <div class="step">
        <span class="step__no" aria-hidden="true">3</span>
        <div style="min-width:0;flex:1">
          <div class="step__title">落子</div>
          <div class="row wrap" style="gap:12px">
            <button class="btn btn--primary" type="submit" id="regSubmit">确认登记</button>
            <button class="btn btn--ghost" type="button" id="regReset">清空对手</button>
            <span class="hint" id="regStatus"></span>
          </div>
        </div>
      </div>
    </form>`;
}

function wireForm(view, params, ctx) {
  const form = $('#regForm');
  const clanSelect = $('#regClan');
  const opponent = $('#regOpponent');
  const briefSlot = $('#briefSlot');
  const status = $('#regStatus');
  const submit = $('#regSubmit');

  let preflightTimer = null;
  let preflightSeq = 0;

  const normalize = (raw) => {
    let value = raw
      .toUpperCase()
      .replace(/[\s　]+/g, '')
      .replace(/[井＃]/g, '#')
      .replace(/O/g, '0');
    if (value && !value.startsWith('#')) value = `#${value}`;
    if (value.startsWith('#')) value = `#${value.slice(1).replace(/#/g, '')}`;
    return value.slice(0, 16);
  };

  opponent.addEventListener('input', () => {
    const clean = normalize(opponent.value);
    if (clean !== opponent.value) opponent.value = clean;
    opponent.setAttribute('aria-invalid', String(clean.length > 1 && !TAG_PATTERN.test(clean)));
    briefSlot.innerHTML = '';
    status.textContent = '';

    clearTimeout(preflightTimer);
    if (!TAG_PATTERN.test(clean)) return;
    preflightTimer = setTimeout(() => preflight(clean), 420);
  });

  async function preflight(tag) {
    const seq = ++preflightSeq;
    briefSlot.innerHTML = `<div class="brief"><span class="skeleton" style="display:block;height:44px"></span></div>`;
    try {
      const data = await api(`/tag/${encodeURIComponent(tag)}`, { prefix: '' });
      if (seq !== preflightSeq || !briefSlot.isConnected) return;
      briefSlot.innerHTML = renderBrief(data);
    } catch (error) {
      if (seq !== preflightSeq || !briefSlot.isConnected) return;
      briefSlot.innerHTML = `<div class="brief" data-tone="err">
        <div class="brief__head">
          <span class="brief__name">查不到对手状态</span>
          ${chip('接口异常', 'lose')}
        </div>
        <p class="hint">${esc(error.message)}　——　仍可提交登记，最终以后端判定为准。</p>
      </div>`;
    }
  }

  $('#regReset')?.addEventListener('click', () => {
    opponent.value = '';
    opponent.removeAttribute('aria-invalid');
    briefSlot.innerHTML = '';
    status.textContent = '';
    opponent.focus();
  });

  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    status.textContent = '';
    const tag = clanSelect.value;
    const opponentTag = normalize(opponent.value);

    if (!tag) {
      toast('先选一个我方部落', 'err');
      return;
    }
    if (!TAG_PATTERN.test(opponentTag)) {
      toast('对手标签格式不对，应为 # 加 3–12 位字母数字', 'err');
      opponent.focus();
      return;
    }
    if (opponentTag === tag) {
      toast('不能把自己登记成对手', 'err');
      return;
    }

    submit.disabled = true;
    submit.setAttribute('aria-busy', 'true');
    submit.textContent = '判定中…';
    try {
      const record = await http.post('/record/', { tag, opponent_tag: opponentTag });
      if (!ctx.alive()) return;
      renderVerdict(record, view, params, ctx);
      invalidateClans();
      await refreshMine();
      toast('登记成功', 'ok');
    } catch (error) {
      status.textContent = error.message;
      status.classList.add('hint--err');
      toast(error.message, 'err');
    } finally {
      submit.disabled = false;
      submit.removeAttribute('aria-busy');
      submit.textContent = '确认登记';
    }
  });
}

function renderBrief(data) {
  const ok = data?.OK || [];
  const lock = data?.LOCK || [];
  const worm = data?.WORM || [];
  const tone = ok.length ? 'ok' : lock.length ? 'lock' : worm.length ? 'worm' : 'err';
  const verdict = ok.length
    ? '可正常匹配'
    : lock.length
      ? '对手处于冻结状态'
      : worm.length
        ? '对手命中寄生虫名单'
        : '联盟系统未返回正常账户';

  const unionChips = [
    ...ok.map((name) => chip(`${name || '正常'}`, 'win')),
    ...lock.map((name) => chip(`${name || '冻结'}`, 'freeze')),
    ...worm.map((name) => chip(`${name || '寄生虫'}`, 'worm')),
  ].join(' ');

  return `<div class="brief" data-tone="${tone}">
    <div class="brief__head">
      <span class="brief__name">${esc(data?.name || '未命名对手')}</span>
      ${chip(verdict, tone === 'ok' ? 'win' : tone === 'lock' ? 'freeze' : tone === 'worm' ? 'worm' : 'lose')}
    </div>
    <div class="brief__grid">
      <div class="brief__cell"><dt>标签</dt><dd class="cell-tag">${esc(data?.tag || '')}</dd></div>
      <div class="brief__cell"><dt>联盟状态</dt><dd>${unionChips || '<span class="muted">—</span>'}</dd></div>
      <div class="brief__cell"><dt>本地合作分</dt><dd class="num">${fmtInt(data?.partner_score ?? 0)}</dd></div>
    </div>
  </div>`;
}

function renderVerdict(record, view, params, ctx) {
  const slot = $('#verdictSlot');
  if (!slot) return;

  const verdict = verdictOf(record);
  const delta = resultDelta(record.result);
  const isPartner = record.state === '合作联盟';
  const before = record.historical_score;
  const after = typeof before === 'number' ? before + delta : '—';
  const opponent = record.opponent_clan || {};

  const deltaNode =
    delta === 0
      ? '<span class="muted">不计分</span>'
      : `<span>${delta > 0 ? '+' : '−'}${Math.abs(delta)}</span>`;

  slot.innerHTML = `
    <section class="verdict verdict--${verdict.kind}" aria-live="polite">
      <div class="verdict__bar">
        <span class="verdict__glyph">${verdict.glyph}</span>
        <div class="verdict__label">
          <span>判定结果</span>
          <span>${esc(verdict.name)}</span>
        </div>
        <div class="verdict__delta">
          ${deltaNode}
          <div class="cell__label" style="text-align:right">${isPartner ? '合作分变动' : '积分变动'}</div>
        </div>
      </div>

      <div class="verdict__body">
        <div class="cell"><span class="cell__label">我方部落</span><span class="cell__value">${esc(
          record.my_clan_name || record.tag || '—',
        )}</span></div>
        <div class="cell"><span class="cell__label">对手</span><span class="cell__value">${esc(
          opponent.name || '—',
        )}</span><span class="cell-tag">${esc(opponent.tag || '')}</span></div>
        <div class="cell"><span class="cell__label">登记状态</span><span class="cell__value">${stateChip(
          record.state,
        )}</span></div>
        <div class="cell"><span class="cell__label">胜负</span><span class="cell__value">${resultWithReverse(
          record.result,
          record.reverse_count,
        )}</span></div>
        <div class="cell"><span class="cell__label">对比方式</span><span class="cell__value">${esc(
          record.method || '—',
        )}</span></div>
        <div class="cell"><span class="cell__label">${isPartner ? '合作分' : '积分'}</span><span class="cell__value cell__value--num">${fmtInt(
          before,
        )} → ${fmtInt(after)}</span></div>
        <div class="cell"><span class="cell__label">轮次</span><span class="cell__value cell__value--num">${esc(
          record.time ?? '—',
        )}</span></div>
        <div class="cell"><span class="cell__label">记录号</span><span class="cell__value cell__value--num">${esc(
          record.id ?? '—',
        )}</span></div>
      </div>

      <div class="verdict__foot">
        <button class="btn btn--primary btn--sm" type="button" id="verdictAgain">再登一条</button>
        <a class="btn btn--sm" href="#/records">看本轮全部</a>
        ${
          can(PERM.SCORE)
            ? `<button class="btn btn--sm" type="button" data-reverse="${esc(record.tag)}">逆转这条</button>`
            : ''
        }
        ${
          can(PERM.DELETE_RECORD)
            ? `<button class="btn btn--sm btn--danger" type="button" data-remove="${esc(record.tag)}">删除这条</button>`
            : ''
        }
      </div>
    </section>`;

  slot.scrollIntoView({ behavior: 'smooth', block: 'nearest' });

  $('#verdictAgain')?.addEventListener('click', () => {
    const input = $('#regOpponent');
    if (input) {
      input.value = '';
      input.focus();
    }
    $('#briefSlot').innerHTML = '';
    slot.innerHTML = '';
  });

  $$('[data-reverse]', slot).forEach((button) => {
    button.addEventListener('click', async () => {
      const ok = await confirmDialog({
        title: '逆转输赢',
        text: `把 ${esc(button.dataset.reverse)} 本轮的胜负反过来，并修正双方积分。`,
        confirmText: '确认逆转',
        danger: true,
      });
      if (!ok) return;
      try {
        await http.post('/record/opposite/', { tag: button.dataset.reverse, time_offset: 0 });
        toast('已逆转', 'ok');
        await registerView(view, params, ctx);
      } catch (error) {
        toast(error.message, 'err');
      }
    });
  });

  $$('[data-remove]', slot).forEach((button) => {
    button.addEventListener('click', async () => {
      const ok = await confirmDialog({
        title: '删除本轮登记',
        text: `删除 ${esc(button.dataset.remove)} 本轮登记并回滚积分；存在积分修正时需先撤销。`,
        confirmText: '确认删除',
        danger: true,
      });
      if (!ok) return;
      try {
        await http.post('/record/delete/', { tag: button.dataset.remove });
        toast('已删除', 'ok');
        slot.innerHTML = '';
        await refreshMine();
      } catch (error) {
        toast(error.message, 'err');
      }
    });
  });
}

async function refreshMine() {
  const host = $('#regMine');
  if (!host) return;
  try {
    const records = await api('/openid/record/');
    const count = $('#regMineCount');
    if (count) count.textContent = `${records.length} 条`;
    host.innerHTML = records.length ? renderMineRows(records) : `<div class="panel__body">${emptyState(
      '本轮还没有登记',
      '填好对手标签提交后，这里会出现本轮的每一条登记。',
    )}</div>`;
  } catch (error) {
    host.innerHTML = `<div class="panel__body"><p class="hint hint--err">${esc(error.message)}</p></div>`;
  }
}

function renderMineRows(records) {
  return `<div class="feed">
    ${records
      .map((record) => {
        const opponent = record.opponent_clan;
        return `<div class="feed__item">
          <span class="feed__tag">${esc(record.tag || '')}</span>
          <div style="min-width:0">
            <div class="row" style="gap:6px;flex-wrap:wrap">
              <span class="cell-strong">${esc(opponent?.name || opponent?.tag || '无对手')}</span>
              ${resultWithReverse(record.result, record.reverse_count)}
            </div>
            <div class="clanrow__meta">
              <span class="cell-tag">积分前 ${fmtInt(record.historical_score)}</span>
              <span class="tag">对比 ${esc(record.method || '—')}</span>
            </div>
          </div>
          <span class="tag">联盟 ${esc(opponent?.union || '—')}</span>
        </div>`;
      })
      .join('')}
  </div>`;
}
