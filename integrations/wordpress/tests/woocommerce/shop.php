<?php
// SPDX-License-Identifier: AGPL-3.0-only
// What the test does and reads inside the shop: `wp eval-file shop.php WHAT …`.
// Answers one line of JSON.
$what = array_shift($args);
$say = function ($x) { echo json_encode($x), "\n"; };
$ACCOUNT = str_repeat('0b', 32);

/** What the ledger holds. */
$ledger = function (callable $change) {
    $kept = json_decode((string) @file_get_contents('/shared/ledger.json'), true) ?: array();
    $change($kept);
    file_put_contents('/shared/ledger.json', json_encode($kept), LOCK_EX);
};
/** A purchase as the runtime writes it (the tests of shop-button.php compare the bytes). */
$buy = function ($number, $order, $item, $cents, $way, $stage, $bought) use ($ledger, $ACCOUNT) {
    $ledger(function (&$kept) use ($number, $order, $item, $cents, $way, $stage, $bought, $ACCOUNT) {
        $kept[bin2hex(capita_shop_at_order(hex2bin($ACCOUNT), hex2bin($order)))] = bin2hex(pack('P', $number));
        $kept[bin2hex(capita_shop_at_purchase((int) $number))] = str_repeat('01', 32) . $ACCOUNT . $item . $order
            . bin2hex(pack('P', $cents) . chr(array_search($way, CAPITA_SHOP_DELIVERY, true)) . chr(array_search($stage, CAPITA_SHOP_STAGES, true))
            . "\0" . pack('P', $bought) . pack('P', 2));
    });
};

switch ($what) {
    case 'set-up': // "yes": orders in tables of their own, "no": as posts
        update_option('woocommerce_custom_orders_table_data_sync_enabled', 'no');
        update_option('woocommerce_custom_orders_table_enabled', $args[0]);
        update_option('woocommerce_coming_soon', 'no');
        update_option('woocommerce_default_country', 'DE');
        update_option('woocommerce_currency', 'EUR');
        update_option('woocommerce_enable_guest_checkout', 'yes');
        update_option('woocommerce_task_list_hidden', 'yes');
        update_option('woocommerce_onboarding_profile', array('skipped' => true));
        update_option('woocommerce_capita_shop_settings', array(
            'enabled' => 'yes', 'sends' => 'no', 'effort_fee' => '3.00', 'nodes' => 'http://127.0.0.1:9944',
            'link' => 'https://systr.app/?give=' . rawurlencode("capita:pay?a=$ACCOUNT&n=Ewa"),
        ));
        $dir = wp_upload_dir()['basedir'] . '/woocommerce_uploads';
        wp_mkdir_p($dir);
        file_put_contents("$dir/song.txt", 'la la la');
        $make = function ($name, $price, $class = 'WC_Product_Simple', $digital = true) {
            $p = new $class();
            $p->set_name($name);
            $p->set_status('publish');
            if ($class === 'WC_Product_Simple') {
                $p->set_regular_price('9.99');
                $p->set_virtual($digital);
            }
            if ($price !== null) {
                $p->update_meta_data('_capita_price', $price);
            }
            return $p;
        };
        $song = $make('Song', '5.00');
        $song->set_downloadable(true);
        $file = new WC_Product_Download();
        $file->set_id('song');
        $file->set_name('song.txt');
        $file->set_file(wp_upload_dir()['baseurl'] . '/woocommerce_uploads/song.txt');
        $song->set_downloads(array($file));
        $song->set_download_expiry(3);
        $made = array('song' => $song->save(), 'talk' => $make('Talk', '7,50')->save(), 'plain' => $make('Plain', null)->save(), 'mug' => $make('Mug', '4.00', 'WC_Product_Simple', false)->save());
        // A lesson in two lengths: the price in Givens stands on the product.
        $lesson = $make('Lesson', '6.00', 'WC_Product_Variable');
        $length = new WC_Product_Attribute();
        $length->set_name('Length');
        $length->set_options(array('short', 'long'));
        $length->set_visible(true);
        $length->set_variation(true);
        $lesson->set_attributes(array($length));
        $made['lesson'] = $lesson->save();
        $long = new WC_Product_Variation();
        $long->set_parent_id($made['lesson']);
        $long->set_attributes(array('length' => 'long'));
        $long->set_regular_price('20');
        $long->set_virtual(true);
        $made['long'] = $long->save();
        $made['classic'] = wp_insert_post(array('post_type' => 'page', 'post_status' => 'publish', 'post_title' => 'Old checkout', 'post_name' => 'old-checkout', 'post_content' => '[woocommerce_checkout]'));
        update_option('shop_test_goods', $made);
        // Addresses with names, as shops have them.
        update_option('permalink_structure', '/%postname%/');
        file_put_contents(ABSPATH . '.htaccess', "RewriteEngine On\nRewriteRule .* - [E=HTTP_AUTHORIZATION:%{HTTP:Authorization}]\nRewriteBase /\nRewriteRule ^index\\.php$ - [L]\nRewriteCond %{REQUEST_FILENAME} !-f\nRewriteCond %{REQUEST_FILENAME} !-d\nRewriteRule . /index.php [L]\n");
        $say(true);
        break;
    case 'goods':
        $say(get_option('shop_test_goods'));
        break;
    case 'state':
        $order = wc_get_order((int) $args[0]);
        $say(array(
            'tables'    => \Automattic\WooCommerce\Utilities\OrderUtil::custom_orders_table_usage_is_enabled(),
            'status'    => $order->get_status(), 'stage' => $order->get_meta('_capita_stage'), 'sale' => $order->get_meta('_capita_sale'),
            'asked'     => array_values(capita_shop_refs($order)), 'refs' => array_keys(capita_shop_refs($order)),
            'may_load'  => $order->is_download_permitted(), 'files' => array_column($order->get_downloadable_items(), 'download_url'),
            'expires'   => array_map(fn($d) => $d->get_access_expires() ? $d->get_access_expires()->getTimestamp() : null, WC_Data_Store::load('customer-download')->get_downloads(array('order_id' => $order->get_id()))),
            'notes'     => array_map(fn($n) => $n->content, wc_get_order_notes(array('order_id' => $order->get_id()))),
            'edit'      => $order->get_edit_order_url(),
            'paid_page' => $order->get_checkout_order_received_url(),
            'pay_page'  => $order->get_checkout_payment_url(),
        ));
        break;
    case 'pay': // number, order's 32 bytes, item, cents, way, stage, days ago
        $buy((int) $args[0], $args[1], $args[2], (int) $args[3], $args[4], $args[5], time() - 86400 * (int) ($args[6] ?? 0));
        $say(true);
        break;
    case 'status':
        wc_get_order((int) $args[0])->update_status($args[1]);
        $say(true);
        break;
    case 'clock': // what the shop does every five minutes
        do_action('capita_shop_look');
        $say(true);
        break;
    case 'mails':
        $lines = array_filter(explode("\n", (string) @file_get_contents('/shared/mails.jsonl')));
        @unlink('/shared/mails.jsonl');
        $say(array_map(fn($l) => json_decode($l, true), array_values($lines)));
        break;
    case 'errors':
        $lines = explode("\n", (string) @file_get_contents('/shared/debug.log'));
        $say(array_values(array_filter($lines, fn($l) => str_contains($l, 'shop-button') || str_contains($l, 'capita') || str_contains($l, 'Capita') || str_contains($l, 'atal error'))));
        break;
}
