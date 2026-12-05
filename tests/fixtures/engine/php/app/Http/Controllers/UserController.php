<?php

namespace App\Http\Controllers;

use App\Models\User;
use App\Services\Billing;

class UserController extends Controller
{
    public function index()
    {
        User::query();

        return (new Billing())->charge();
    }

    // Controllers extend the framework, which may call any public method: kept.
    public function export()
    {
    }
}
