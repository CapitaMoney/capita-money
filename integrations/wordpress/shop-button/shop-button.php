<?php
/**
 * Plugin Name:          Shop button
 * Description:          Your WooCommerce shop also takes payments from the app: the order page shows a code, the buyer's app pays, the shop sees it on the ledger.
 * Version:              0.1.0
 * Requires at least:    6.4
 * Requires PHP:         8.1
 * Requires Plugins:     woocommerce
 * WC requires at least: 8.3
 * License:              AGPL-3.0-only
 * License URI:          https://www.gnu.org/licenses/agpl-3.0.html
 * Text Domain:          shop-button
 *
 * SPDX-License-Identifier: AGPL-3.0-only
 * Rule 38 (O83, O84), task 2.63, ADR 0091. For shops on their own site. The
 * plugin holds no key and moves nothing: it asks for an amount and reads the
 * ledger. Prices are the shop's own, product by product – never computed
 * from another currency (rule 3: nothing is exchanged).
 */

if (!defined('ABSPATH')) {
    exit;
}

// The names, set here and nowhere else (the app's core/words.js; rule 34).
const CAPITA_SHOP_WORDS = array(
    'app'   => 'SysTr',
    'units' => 'Givens',
    'web'   => 'https://systr.app/',
);
const CAPITA_SHOP_ID = 'capita_shop';
/** The product field with the price. */
const CAPITA_SHOP_PRICE = '_capita_price';
const CAPITA_SHOP_CRON = 'capita_shop_look';
/** Orders older than this are not looked at any more. */
const CAPITA_SHOP_DAYS = 120;

require_once __DIR__ . '/includes/chain.php';
require_once __DIR__ . '/includes/order.php';
require_once __DIR__ . '/includes/texts.php';

// ---------------------------------------------------------------- settings

/** The settings of the payment method, read once. */
function capita_shop_settings()
{
    $raw = (array) get_option('woocommerce_' . CAPITA_SHOP_ID . '_settings', array());
    $of = function ($key, $default) use ($raw) {
        return isset($raw[$key]) ? $raw[$key] : $default;
    };
    $salt = get_option('capita_shop_salt', '');
    if ($salt === '') {
        $salt = bin2hex(random_bytes(32));
        add_option('capita_shop_salt', $salt, '', false);
    }
    return array(
        'on'         => $of('enabled', 'no') === 'yes',
        'shop'       => capita_shop_account($of('link', '')),
        'nodes'      => capita_shop_nodes($of('nodes', '')),
        'sends'      => $of('sends', 'no') === 'yes',
        'effort_fee' => (int) capita_shop_cents($of('effort_fee', '3.00')),
        'salt'       => $salt,
    );
}

/** The nodes, one per line; only https, or this very computer. */
function capita_shop_nodes($text)
{
    $good = array();
    foreach (preg_split('/\s+/', trim((string) $text)) as $url) {
        if (preg_match('#^(https://[^\s]+|http://(127\.0\.0\.1|localhost|\[::1\])(:\d+)?(/\S*)?)$#', $url)) {
            $good[] = $url;
        }
    }
    return array_values(array_unique($good));
}

/** The ways to ask the nodes of the settings. */
function capita_shop_asks(array $urls)
{
    return array_map(function ($url) {
        return function ($method, $params) use ($url) {
            $answer = wp_remote_post($url, array(
                'timeout'             => 8,
                'redirection'         => 0,
                'limit_response_size' => 65536,
                'headers'             => array('content-type' => 'application/json'),
                'body'                => wp_json_encode(array('jsonrpc' => '2.0', 'id' => 1, 'method' => $method, 'params' => $params)),
            ));
            if (is_wp_error($answer) || wp_remote_retrieve_response_code($answer) !== 200) {
                throw new UnexpectedValueException('node: no answer');
            }
            $said = json_decode(wp_remote_retrieve_body($answer), true);
            if (!is_array($said) || isset($said['error']) || !array_key_exists('result', $said)) {
                throw new UnexpectedValueException('node: an error');
            }
            return $said['result'];
        };
    }, $urls);
}

// ---------------------------------------------------------------- the payment method

add_action('plugins_loaded', function () {
    if (!class_exists('WC_Payment_Gateway')) {
        return;
    }
    require_once __DIR__ . '/includes/gateway.php';
    add_filter('woocommerce_payment_gateways', function ($gateways) {
        $gateways[] = 'Capita_Shop_Gateway';
        return $gateways;
    });
});

add_action('before_woocommerce_init', function () {
    $features = '\Automattic\WooCommerce\Utilities\FeaturesUtil';
    if (class_exists($features)) {
        $features::declare_compatibility('custom_order_tables', __FILE__, true);
        $features::declare_compatibility('cart_checkout_blocks', __FILE__, true);
    }
});

// The checkout made of blocks asks for payment methods its own way.
add_action('woocommerce_blocks_payment_method_type_registration', function ($registry) {
    require_once __DIR__ . '/includes/blocks.php';
    $registry->register(new Capita_Shop_Blocks());
});

// ---------------------------------------------------------------- a price per product

add_action('woocommerce_product_options_pricing', function () {
    woocommerce_wp_text_input(array(
        'id'          => CAPITA_SHOP_PRICE,
        'label'       => capita_shop_text('price'),
        'description' => capita_shop_text('price_help'),
        'desc_tip'    => true,
        'data_type'   => 'decimal',
    ));
});
// WooCommerce has checked the form and the right to edit before this runs.
add_action('woocommerce_admin_process_product_object', function ($product) {
    $text = isset($_POST[CAPITA_SHOP_PRICE]) ? sanitize_text_field(wp_unslash($_POST[CAPITA_SHOP_PRICE])) : '';
    $cents = capita_shop_cents($text);
    $product->update_meta_data(CAPITA_SHOP_PRICE, $cents === null ? '' : number_format($cents / 100, 2, '.', ''));
});

// ---------------------------------------------------------------- looking at the ledger

// The order page asks every few seconds while it is open.
add_action('rest_api_init', function () {
    register_rest_route('capita-shop/v1', '/order/(?P<id>\d+)', array(
        'methods'             => 'GET',
        'permission_callback' => '__return_true', // the order's own key is the permission
        'callback'            => 'capita_shop_rest',
    ));
});

function capita_shop_rest($request)
{
    $order = wc_get_order((int) $request['id']);
    $key = $request->get_param('key');
    if (!$order || !is_string($key) || !hash_equals($order->get_order_key(), $key) || $order->get_payment_method() !== CAPITA_SHOP_ID) {
        return new WP_Error('capita_shop_unknown', 'unknown', array('status' => 404));
    }
    // However many pages ask: the nodes are asked once in five seconds.
    $just = 'capita_shop_' . $order->get_id();
    $state = get_transient($just);
    if ($state === false) {
        set_transient($just, 'wait', 5);
        $refs = $order->get_meta(CAPITA_SHOP_REFS);
        $state = capita_shop_check($order, capita_shop_asks(capita_shop_settings()['nodes']));
        if ($state !== 'paid' && $order->get_meta(CAPITA_SHOP_REFS) !== $refs) {
            $state = 'again'; // a new number: the page shows a new code
        }
        set_transient($just, $state, 5);
    }
    $answer = new WP_REST_Response(array('state' => $state));
    $answer->header('Cache-Control', 'no-store');
    return $answer;
}

// And every five minutes for whoever closed the page.
add_filter('cron_schedules', function ($all) {
    $all['capita_shop'] = array('interval' => 300, 'display' => 'Shop button');
    return $all;
});
add_action('init', function () {
    if (!wp_next_scheduled(CAPITA_SHOP_CRON)) {
        wp_schedule_event(time() + 60, 'capita_shop', CAPITA_SHOP_CRON);
    }
});
register_deactivation_hook(__FILE__, function () {
    wp_clear_scheduled_hook(CAPITA_SHOP_CRON);
});
add_action(CAPITA_SHOP_CRON, 'capita_shop_look');

/** A handful of orders, by chance, so that none is always last. */
function capita_shop_look()
{
    $asks = capita_shop_asks(capita_shop_settings()['nodes']);
    if (!$asks) {
        return;
    }
    $some = function ($statuses) {
        return wc_get_orders(array(
            'payment_method' => CAPITA_SHOP_ID,
            'status'         => $statuses,
            'date_created'   => '>' . (time() - CAPITA_SHOP_DAYS * DAY_IN_SECONDS),
            'limit'          => 25,
            'orderby'        => 'rand',
        ));
    };
    foreach ($some(array('wc-pending', 'wc-on-hold', 'wc-failed', 'wc-cancelled')) as $order) {
        if (capita_shop_check($order, $asks) === 'failed') {
            return; // the node is away: next time
        }
    }
    foreach ($some(array('wc-processing', 'wc-completed', 'wc-on-hold')) as $order) {
        capita_shop_follow($order, $asks);
    }
}

// ---------------------------------------------------------------- the shop's own view

// The same code on the order in the admin pages: the owner's app opens it as
// the seller ("It is on its way", "Give it back").
add_action('woocommerce_admin_order_data_after_billing_address', function ($order) {
    if ($order->get_payment_method() !== CAPITA_SHOP_ID || $order->get_meta(CAPITA_SHOP_SALE) === '') {
        return;
    }
    echo '<div class="capita-shop"><p><strong>' . esc_html(capita_shop_text('title')) . '</strong><br>'
        . esc_html(capita_shop_text('owner')) . '</p>' . capita_shop_qr(capita_shop_link($order, get_bloginfo('name')), 160) . '</div>';
});

/** The code as a picture; drawn in the page itself, nothing is asked from elsewhere. */
function capita_shop_qr($link, $size, $more = '')
{
    return '<div class="capita-shop-qr" style="background:#fff;padding:12px;width:' . (int) $size . 'px" role="img" aria-label="'
        . esc_attr(capita_shop_text('code')) . '" data-link="' . esc_attr($link) . '" ' . $more . '></div>'
        . '<script type="module" src="' . esc_url(plugins_url('assets/pay.js', __FILE__)) . '"></script>';
}
