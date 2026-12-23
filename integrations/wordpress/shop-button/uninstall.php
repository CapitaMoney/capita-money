<?php
// SPDX-License-Identifier: AGPL-3.0-only
// The settings go; what is written with orders and products stays with them.
if (!defined('WP_UNINSTALL_PLUGIN')) {
    exit;
}
delete_option('woocommerce_capita_shop_settings');
delete_option('capita_shop_salt');
delete_option('capita_shop_page_open');
delete_option('capita_shop_page_paid');
