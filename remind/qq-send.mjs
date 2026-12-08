// QQ 单聊主动消息发送。协议照抄 NAS 上已验证的教练定时侧（coach-src/qq.js）：
//   1. POST https://bots.qq.com/app/getAppAccessToken  {appId, clientSecret} -> {access_token}
//   2. POST https://api.sgroup.qq.com/v2/users/{openid}/messages
//      header: authorization: QQBot <token>；body: {content, msg_type: 0, msg_seq: 1}
// 401/Token 失效时自动重取一次重发。对外只暴露 sendC2c({appid, secret, openid, text}) -> {ok, error?}。

const TOKEN_URL = 'https://bots.qq.com/app/getAppAccessToken';
const API_BASE = 'https://api.sgroup.qq.com';

async function getAccessToken({ appid, secret, fetchImpl = fetch }) {
  const res = await fetchImpl(TOKEN_URL, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ appId: appid, clientSecret: secret }),
  });
  if (!res.ok) throw new Error(`access_token failed: ${res.status}`);
  const data = await res.json();
  if (!data?.access_token) throw new Error('access_token missing in response');
  return data.access_token;
}

async function sendOnce({ openid, text, token, fetchImpl }) {
  const res = await fetchImpl(`${API_BASE}/v2/users/${openid}/messages`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `QQBot ${token}` },
    body: JSON.stringify({ content: text, msg_type: 0, msg_seq: 1 }),
  });
  if (!res.ok) {
    const body = await res.text().catch(() => '');
    const err = new Error(`send failed: ${res.status} ${body.slice(0, 200)}`);
    err.status = res.status;
    throw err;
  }
  return res.json().catch(() => ({}));
}

export function makeSender({ appid, secret, fetchImpl = fetch }) {
  let token = null;
  return async function sendC2c({ openid, text }) {
    try {
      if (!token) token = await getAccessToken({ appid, secret, fetchImpl });
      await sendOnce({ openid, text, token, fetchImpl });
      return { ok: true };
    } catch (err) {
      // token 失效（401）重取一次；其余错误直接返回失败
      if (err.status === 401 && token) {
        try {
          token = await getAccessToken({ appid, secret, fetchImpl });
          await sendOnce({ openid, text, token, fetchImpl });
          return { ok: true };
        } catch (err2) {
          return { ok: false, error: err2.message };
        }
      }
      return { ok: false, error: err.message };
    }
  };
}

// 兼容直接调用形式；常驻 loop 请用 makeSender 复用 token
export async function sendC2c({ appid, secret, openid, text, fetchImpl = fetch }) {
  const send = makeSender({ appid, secret, fetchImpl });
  return send({ openid, text });
}
