# Kudos button – WordPress plugin

Rule 38 and 45, task 2.38. A button and a badge on your own site: visitors who like your work give you kudos with the app. Kudos are thanks, never a sale.

1. In the app: Settings → "Your kudos button" → "Copy the link" (only on a network, not in the demo).
2. WordPress: copy this folder to `wp-content/plugins/kudos-button/` (or zip it and upload under Plugins → Add new), activate it.
3. Settings → Kudos button: paste the link, save.
4. Put `[kudos_button]` or `[kudos_badge]` on a page, or add the widget "Kudos button" to a sidebar.

A visitor's click opens the web app; it asks on its home screen whether to give kudos and how much. The plugin keeps the link only (option `kudos_button_link`, removed on uninstall), loads nothing from elsewhere and sends nothing.

Texts: English and German, by the site's language. The app's name, the unit and the web app's address are set once at the top of `kudos-button.php` (as in the app's `core/words.js`).

Not yet: "also buy with the app" for own-site shops (WooCommerce) – needs a payment that names the order (task map 2.63); kudos for sites without an account, reserved for them (2.64).
