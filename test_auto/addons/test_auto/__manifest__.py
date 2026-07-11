# -*- coding: utf-8 -*-
{
    'name': "test_auto",
    'version': "1.0.0",
    'category': "Uncategorized",
    'summary': "模块简短描述",
    'description': """
模块详细描述
    """,
    'author': "DTCloud",
    'website': "https://www.dtcloud.com",
    'depends': ['base'],
    'data': [
        'security/ir.model.access.csv',
        'views/menu.xml',
        'views/test_auto_view.xml',
    ],
    'demo': [],
    'installable': True,
    'application': False,
    'auto_install': False,
    'license': 'LGPL-3',
}
