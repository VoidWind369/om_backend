// ============================================================================
// api.js · 接口层
// 统一包络：{ code, msg, data }，code=false 视为业务失败，msg 可直接展示。
// 401 会清空本地 token 并广播 om:unauthorized，由外壳统一回到登录门。
// ============================================================================

const TOKEN_KEY = 'om.token.v1';

export const tokenStore = {
  get() {
    try {
      return localStorage.getItem(TOKEN_KEY) || '';
    } catch {
      return '';
    }
  },
  set(token) {
    try {
      localStorage.setItem(TOKEN_KEY, token);
    } catch {
      /* 隐私模式下写入可能失败，忽略即可 */
    }
  },
  clear() {
    try {
      localStorage.removeItem(TOKEN_KEY);
    } catch {
      /* 同上 */
    }
  },
};

export class ApiError extends Error {
  constructor(message, status = 0) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
  }
}

/**
 * 以当前文档地址为基准解析应用内路径。
 * 根路径部署得到 /xxx，反代子路径部署（如 /om/）得到 /om/xxx，无需写死前缀。
 */
export function appUrl(relPath) {
  return new URL(relPath.replace(/^\/+/, ''), document.baseURI);
}

/**
 * 调用后端接口。
 * @param {string} path 以 / 开头，自动补 /api/v1 前缀
 * @param {{method?:string, body?:object, query?:object, prefix?:string}} options
 */
export async function api(path, options = {}) {
  const { method = 'GET', body, query, prefix = '/api/v1' } = options;

  const url = appUrl(prefix + path);
  if (query) {
    for (const [key, value] of Object.entries(query)) {
      if (value === undefined || value === null || value === '') continue;
      url.searchParams.set(key, String(value));
    }
  }

  const headers = {};
  const token = tokenStore.get();
  if (token) headers.token = token;

  let payload;
  if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    payload = JSON.stringify(body);
  }

  let response;
  try {
    response = await fetch(url, { method, headers, body: payload });
  } catch {
    throw new ApiError('连不上服务，检查后端是否在运行');
  }

  if (response.status === 401) {
    tokenStore.clear();
    window.dispatchEvent(new CustomEvent('om:unauthorized'));
    throw new ApiError('登录已过期，请重新接入', 401);
  }

  let json;
  try {
    json = await response.json();
  } catch {
    throw new ApiError(`服务返回异常（HTTP ${response.status}）`, response.status);
  }

  if (json && json.code === false) {
    throw new ApiError(json.msg || '操作失败', response.status);
  }

  return json.data;
}

export const http = {
  get: (path, query) => api(path, { query }),
  post: (path, body) => api(path, { method: 'POST', body }),
  put: (path, body) => api(path, { method: 'PUT', body }),
  del: (path, body) => api(path, { method: 'DELETE', body }),
};
