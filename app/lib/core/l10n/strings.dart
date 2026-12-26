import 'package:flutter/widgets.dart';

String pending(BuildContext context) =>
    Localizations.localeOf(context).languageCode == 'ru'
    ? 'РњРѕРґСѓР»СЊ РІ СЂР°Р·СЂР°Р±РѕС‚РєРµ'
    : 'Module under development';
