const labels = {
    scan: '请使用手机扫码',
    confirm: '已扫码，请在手机上确认',
    verify: '请在原浏览器完成本人身份验证',
    expired: '二维码已过期，请在原浏览器刷新',
    manual: '请在原浏览器查看登录状态或重新打开扫码弹窗',
    complete: '已登录，接管结束',
    closed: '接管已结束',
};
const qr = document.querySelector('#qr');
const state = document.querySelector('#state');
const site = document.querySelector('#site');
let version;

function clear() {
    qr.hidden = true;
    qr.removeAttribute('src');
    version = null;
}

async function poll() {
    try {
        const response = await fetch('./state', {cache: 'no-store'});
        if (!response.ok) throw Error();
        const current = await response.json();
        site.textContent = current.site;
        state.textContent = labels[current.status];
        if (!current.version) {
            clear();
        } else if (current.version !== version) {
            clear();
            version = current.version;
            qr.src = './image?v=' + version;
        }
        if (current.status === 'complete' || current.status === 'closed') return;
    } catch {
        clear();
        state.textContent = '与浏览器的连接已断开';
    }
    setTimeout(poll, 1500);
}

qr.onload = () => { if (version) qr.hidden = false; };
qr.onerror = clear;
poll();
