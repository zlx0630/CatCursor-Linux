'use strict';
// Linux host glue for the upstream CatCursor page: a QWebChannel object
// (`bridge`) replaces the WebKit message handler and delivers native input.
(function () {
    const queue = [];
    let bridge = null;

    window.post = function (message) {
        message = String(message);
        if (bridge) bridge.message(message);
        else queue.push(message);
    };

    new QWebChannel(qt.webChannelTransport, function (channel) {
        bridge = channel.objects.bridge;
        window.qtBridge = bridge;
        bridge.command.connect(function (payload) {
            const a = JSON.parse(payload);
            if (a[0] === 'world') setWorld(a[1], a[2]);
            else if (a[0] === 'input') input(a[1], a[2], a[3], a[4], a[5], a[6], a[7]);
            else if (a[0] === 'stop') stopCat();
            else if (a[0] === 'lowpower') setLowPower(!!a[1]);
        });
        for (const m of queue.splice(0)) bridge.message(m);
    });
})();
