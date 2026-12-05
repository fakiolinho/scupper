<?php

namespace App\Http\Controllers\Auth;

use App\Http\Controllers\Controller;

// Routed by Auth::routes() in routes/web.php, which never names it.
class LoginController extends Controller
{
    public function showLoginForm()
    {
        return view('auth.login');
    }
}
