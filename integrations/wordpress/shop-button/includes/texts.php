<?php
/**
 * The texts, English and German (rule 25); {app} and {units} are filled in,
 * {amount} by whoever shows it.
 *
 * SPDX-License-Identifier: AGPL-3.0-only
 */

if (!defined('ABSPATH')) {
    exit;
}

function capita_shop_text($key)
{
    $lang = strpos(determine_locale(), 'de') === 0 ? 'de' : 'en';
    return strtr(capita_shop_texts()[$lang][$key], array('{app}' => CAPITA_SHOP_WORDS['app'], '{units}' => CAPITA_SHOP_WORDS['units']));
}

function capita_shop_texts()
{
    return array(
        'en' => array(
            'title'         => '{units} with {app}',
            'what'          => 'Buyers pay with the app. The {units} are held in the buyer’s account until the goods are there.',
            'buyer'         => 'After ordering you see a code. Scan it with {app}: the {units} are held until you have your goods.',
            'on'            => 'On',
            'link'          => 'Your payment code',
            'link_help'     => 'In {app}: Settings → “Your kudos button” → “Copy the link”. It names the account that is paid. You must be verified.',
            'link_wrong'    => 'That is not a link from {app}. Copy it again in the app.',
            'nodes'         => 'Nodes',
            'nodes_help'    => 'Where the shop asks whether an order is paid: https addresses, one per line. With several, all must say the same. The shop believes them, so use your own or ones you trust.',
            'nodes_wrong'   => 'Only https addresses are taken (or http on this computer).',
            'sends'         => 'Goods that are sent',
            'sends_help'    => 'Also offer it for goods that are sent. The postage itself cannot be paid with {units}: agree on it with the buyer.',
            'fee'           => 'Packing and posting',
            'fee_help'      => 'Added in {units} when goods are sent.',
            'price'         => 'Price in {units}',
            'price_help'    => 'Your own price for one piece, not a conversion; for a product with variations it is the price of each. Empty: this product is not sold for {units}. Coupons and extra fees of the cart do not change it.',
            'cannot'        => 'This order cannot be paid with {app}.',
            'code'          => 'Code of the order for {app}',
            'now'           => 'Now pay with {app}',
            'scan'          => 'Scan the code with {app}, or open it on this device. It asks for {amount} {units}.',
            'open'          => 'Open in {app}',
            'watching'      => 'Waiting for the payment …',
            'is_paid'       => 'Paid with {app}',
            'after'         => '{amount} {units} are held for this order. A download opens as soon as the shop says it is ready. When your goods are there, scan the code again and confirm. If something is wrong, say so there.',
            'owner'         => 'Paid and held. Scan this code with your own {app} and say when the goods are on their way or the download is ready. If you do not say it within 7 days, the buyer can take the {units} back.',
            'waiting_note'  => 'Waiting for the payment with {app}.',
            'paid_note'     => 'Paid with {app}: {amount} {units}, held in the buyer’s account until the goods are there. No money in the shop’s currency was received.',
            'late'          => 'Paid after the order was cancelled. Send it after all, or give the {units} back in the app.',
            'odd'           => 'Somebody made another payment under the number of this order. Do not send anything for it; give it back in the app. The buyer now sees a new code.',
            'edited'        => 'Paid, but the order was changed after its code was shown. Compare the amount with the goods before you send anything; if it does not fit, give the {units} back in the app.',
            'give_back'     => 'The {units} are still held. Changing the order here does not give them back: do that in {app} with the code of this order.',
            'remind_title'  => 'Order {order}: please say in {app} that it is on its way',
            'remind'        => 'This order has been paid for days, and nobody has said in {app} that the goods are on their way or the download is ready. 7 days after the payment the buyer can take the {units} back. Scan the code of the order in the shop’s admin pages with your own {app}.',
            'lost_note'     => 'The ledger does not show the payment of this order any more. Look at the order in {app}.',
            'finished'      => 'This order is finished.',
            'busy'          => 'One moment: the payment of this order is just being looked up. Please try again.',
            'owner_odd'     => 'Somebody else’s payment under a number of this order. Do not send anything for it. Scan this code with your own {app} and give the {units} back.',
            'refunded_note' => 'The buyer has the {units} back.',
            'sent_note'     => '{app}: marked as sent or ready.',
            'complained_note' => '{app}: the buyer says something is wrong. Talk to each other; else the team decides.',
            'ended_note'    => '{app}: finished. The {units} are yours.',
        ),
        'de' => array(
            'title'         => '{units} mit {app}',
            'what'          => 'Bezahlt wird mit der App. Die {units} bleiben zurückgelegt auf dem Konto der zahlenden Person, bis die Ware da ist.',
            'buyer'         => 'Nach der Bestellung sehen Sie einen Code. Scannen Sie ihn mit {app}: Die {units} bleiben zurückgelegt, bis Sie Ihre Ware haben.',
            'on'            => 'Aktiv',
            'link'          => 'Ihr Zahlungscode',
            'link_help'     => 'In {app}: Einstellungen → „Ihr Kudos-Knopf“ → „Link kopieren“. Er nennt das Konto, das bezahlt wird. Sie müssen verifiziert sein.',
            'link_wrong'    => 'Das ist kein Link aus {app}. Bitte kopieren Sie ihn in der App neu.',
            'nodes'         => 'Knoten',
            'nodes_help'    => 'Hier fragt der Laden nach, ob eine Bestellung bezahlt ist: https-Adressen, eine pro Zeile. Bei mehreren müssen alle dasselbe sagen. Der Laden glaubt ihnen; nehmen Sie eigene oder solche, denen Sie vertrauen.',
            'nodes_wrong'   => 'Es gelten nur https-Adressen (oder http auf diesem Rechner).',
            'sends'         => 'Ware, die verschickt wird',
            'sends_help'    => 'Auch für Ware anbieten, die verschickt wird. Das Porto selbst lässt sich nicht mit {units} bezahlen: Sprechen Sie es miteinander ab.',
            'fee'           => 'Verpacken und Verschicken',
            'fee_help'      => 'Kommt in {units} dazu, wenn Ware verschickt wird.',
            'price'         => 'Preis in {units}',
            'price_help'    => 'Ihr eigener Preis für ein Stück, keine Umrechnung; bei Varianten gilt er für jede. Leer: Dieses Produkt gibt es nicht für {units}. Gutscheine und Gebühren im Warenkorb ändern ihn nicht.',
            'cannot'        => 'Diese Bestellung lässt sich nicht mit {app} bezahlen.',
            'code'          => 'Code der Bestellung für {app}',
            'now'           => 'Jetzt mit {app} bezahlen',
            'scan'          => 'Scannen Sie den Code mit {app} oder öffnen Sie ihn auf diesem Gerät. Es geht um {amount} {units}.',
            'open'          => 'In {app} öffnen',
            'watching'      => 'Warten auf die Zahlung …',
            'is_paid'       => 'Mit {app} bezahlt',
            'after'         => 'Für diese Bestellung sind {amount} {units} zurückgelegt. Ein Download öffnet sich, sobald der Laden ihn als bereit meldet. Wenn Ihre Ware da ist, scannen Sie den Code noch einmal und bestätigen Sie. Stimmt etwas nicht, melden Sie es dort.',
            'owner'         => 'Bezahlt und zurückgelegt. Scannen Sie diesen Code mit Ihrer eigenen {app} und melden Sie, wenn die Ware unterwegs oder der Download bereit ist. Ohne diese Meldung lassen sich die {units} nach 7 Tagen zurücknehmen.',
            'waiting_note'  => 'Warten auf die Zahlung mit {app}.',
            'paid_note'     => 'Mit {app} bezahlt: {amount} {units}, zurückgelegt, bis die Ware da ist. In der Währung des Ladens ist kein Geld eingegangen.',
            'late'          => 'Nach der Stornierung bezahlt. Verschicken Sie die Ware doch noch oder geben Sie die {units} in der App zurück.',
            'odd'           => 'Unter der Nummer dieser Bestellung gab es eine andere Zahlung. Verschicken Sie dafür nichts; geben Sie sie in der App zurück. Auf der Bestellseite steht jetzt ein neuer Code.',
            'edited'        => 'Bezahlt, aber die Bestellung wurde geändert, nachdem der Code zu sehen war. Vergleichen Sie Betrag und Ware, bevor Sie etwas verschicken; passt es nicht, geben Sie die {units} in der App zurück.',
            'give_back'     => 'Die {units} sind weiter zurückgelegt. Eine Änderung hier gibt sie nicht zurück: Das geht in {app} mit dem Code dieser Bestellung.',
            'remind_title'  => 'Bestellung {order}: Bitte in {app} als unterwegs melden',
            'remind'        => 'Diese Bestellung ist seit Tagen bezahlt, aber noch hat niemand in {app} gemeldet, dass die Ware unterwegs oder der Download bereit ist. 7 Tage nach der Zahlung lassen sich die {units} zurücknehmen. Scannen Sie den Code der Bestellung in der Verwaltung des Ladens mit Ihrer eigenen {app}.',
            'lost_note'     => 'Das Hauptbuch zeigt die Zahlung dieser Bestellung nicht mehr. Sehen Sie in {app} nach der Bestellung.',
            'finished'      => 'Diese Bestellung ist abgeschlossen.',
            'busy'          => 'Einen Moment: Die Zahlung dieser Bestellung wird gerade geprüft. Bitte versuchen Sie es noch einmal.',
            'owner_odd'     => 'Eine fremde Zahlung unter einer Nummer dieser Bestellung. Verschicken Sie dafür nichts. Scannen Sie diesen Code mit Ihrer eigenen {app} und geben Sie die {units} zurück.',
            'refunded_note' => 'Die {units} sind zurückgegeben.',
            'sent_note'     => '{app}: als verschickt oder bereit gemeldet.',
            'complained_note' => '{app}: Es gibt eine Beschwerde. Sprechen Sie miteinander, sonst entscheidet das Team.',
            'ended_note'    => '{app}: abgeschlossen. Die {units} gehören Ihnen.',
        ),
    );
}
