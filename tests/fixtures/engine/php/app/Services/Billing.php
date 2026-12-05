<?php

namespace App\Services;

class Billing
{
    public const RATE = 1;

    public function charge()
    {
        (new \GuzzleHttp\Client())->post('/charge');

        return self::RATE;
    }

    public function refund()
    {
    }

    private function unusedPrivate()
    {
    }
}
