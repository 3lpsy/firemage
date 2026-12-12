// With site empty the SDK posts HTTPS to this plain-HTTP origin, so its batches are kept in the page instead.
window.__rum = [];
const original = window.fetch.bind(window);
window.fetch = (input, init) => {
    if (String((input && input.url) || input).includes('/rum/v1/')) {
        window.__rum.push(init && init.body);
        return Promise.resolve(new Response('', {status: 202}));
    }
    return original(input, init);
};
navigator.sendBeacon = (url, body) => (String(url).includes('/rum/v1/') ? (window.__rum.push(body), true) : false);
