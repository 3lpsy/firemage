use crate::support::Harness;
use anyhow::{Result, ensure};
use serde_json::json;
use thirtyfour::extensions::cdp::ChromeDevTools;

/// Exercise a populated editor through rotation and a short keyboard-sized viewport.
pub async fn check(h: &Harness, name: &str) -> Result<()> {
    h.loaded().await?;
    h.driver.execute_async("const done=arguments[arguments.length-1];requestAnimationFrame(()=>requestAnimationFrame(done))",vec![]).await?;
    h.driver.execute(r#"
        const dialogs=[...document.querySelectorAll('[role=dialog]')];
        const root=dialogs.at(-1)||[...document.querySelectorAll('.form-page')].find(el=>el.getClientRects().length)||document.querySelector('main');
        window.__formReflow={root,path:location.pathname,active:document.activeElement,
            fields:[...root.querySelectorAll('input,select,textarea')].map(el=>({el,value:el.value,checked:el.checked})),
            x:scrollX,y:scrollY,scroll:[root,...root.querySelectorAll('*')].filter(el=>el.scrollHeight>el.clientHeight||el.scrollWidth>el.clientWidth).map(el=>({el,x:el.scrollLeft,y:el.scrollTop}))};
    "#, vec![]).await?;
    let result = check_viewports(h, name).await;
    let cdp = ChromeDevTools::new(h.driver.handle.clone());
    cdp.execute_cdp("Emulation.clearDeviceMetricsOverride")
        .await?;
    cdp.execute_cdp_with_params(
        "Emulation.setTouchEmulationEnabled",
        json!({"enabled":false}),
    )
    .await?;
    h.driver
        .execute(
            "const old=window.__formReflow;for(const {el,x,y} of old.scroll){el.scrollLeft=x;el.scrollTop=y;}scrollTo(old.x,old.y);delete window.__formReflow",
            vec![],
        )
        .await?;
    result
}

async fn check_viewports(h: &Harness, name: &str) -> Result<()> {
    for (width, height) in [
        (320, 640),
        (390, 844),
        (844, 390),
        (390, 500),
        (768, 1000),
        (1440, 1000),
    ] {
        h.phone_viewport(width, height).await?;
        let label = format!("form-{name}-{width}x{height}");
        h.assert_reflow(&label).await?;
        let defects = h.driver.execute(r#"
            const saved=window.__formReflow,root=saved.root,errors=[];
            if(!root.isConnected||location.pathname!==saved.path) errors.push('editor or route replaced');
            if(saved.fields.some(({el,value,checked})=>!el.isConnected||el.value!==value||el.checked!==checked)) errors.push('draft lost');
            if(document.activeElement!==saved.active) errors.push('focus lost');
            const scope=root.getBoundingClientRect();
            if(scope.left < -1 || scope.right > innerWidth+1) errors.push('editor outside viewport');
            const visible=el=>el.getClientRects().length && getComputedStyle(el).visibility!=='hidden';
            for(const el of root.querySelectorAll('input,select,textarea,button,a.button,a.icon-button,a.secret-field-action')) {
                if(!visible(el)||el.closest('.tabs,.form-index')) continue;
                const r=el.getBoundingClientRect();
                if((innerWidth<=800||(innerWidth<=1000&&innerHeight<=450)) && el.matches('button,a.button,a.icon-button,a.secret-field-action') && (r.width<43||r.height<43)) errors.push('small touch target '+(el.id||el.getAttribute('aria-label')||el.textContent.trim()));
                if(el.closest('table')) continue;
                const field=el.closest('.field'),bounds=field?field.getBoundingClientRect():scope;
                if(r.width && (r.left<Math.max(scope.left,bounds.left)-1||r.right>Math.min(scope.right,bounds.right)+1)) errors.push('clipped control '+(el.id||el.getAttribute('aria-label')||el.tagName));
            }
            if(root.matches('[role=dialog]')) {
                if(scope.top < -1 || scope.bottom > innerHeight+1) errors.push('dialog outside viewport');
                const last=[...root.querySelectorAll('button')].filter(visible).at(-1);
                if(last) {
                    last.scrollIntoView({block:'nearest'});
                    const r=last.getBoundingClientRect();
                    if(r.top<scope.top-1||r.bottom>scope.bottom+1) errors.push('dialog action unreachable');
                }
            }
            return errors;
        "#, vec![]).await?.convert::<Vec<String>>()?;
        h.driver.execute(r#"
            const {root,active}=window.__formReflow;
            if(!root.matches('[role=dialog]') && root.contains(active) && active!==root && active.getClientRects().length) {
                active.scrollIntoView({block:'center',inline:'nearest'});
            }
        "#,vec![]).await?;
        h.screenshot(&label).await?;
        ensure!(
            defects.is_empty(),
            "responsive form defects at {label}: {defects:?}"
        );
    }
    Ok(())
}
