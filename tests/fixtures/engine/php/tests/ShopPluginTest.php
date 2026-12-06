<?php

namespace Tests;

use App\Integrations\ShopPlugin;

class ShopPluginTest extends \PHPUnit\Framework\TestCase
{
    public function test_it_installs(): void
    {
        (new ShopPlugin())->install();
    }
}
